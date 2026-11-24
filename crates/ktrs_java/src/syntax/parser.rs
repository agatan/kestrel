//! Declaration-level Java 21 parser, written from the JLS (chapters 7-9, 15 for the expression
//! subset). Bodies are skipped by balanced bracket scanning over tokens (the lexer has already
//! consumed strings, character literals, text blocks and comments, so braces inside them never
//! count). Errors are recorded and parsing resumes at the next member; the parser never panics and
//! always terminates (every loop consumes a token or exits).

use ktrs_sema::name::Name;

use super::ast::*;
use super::lexer::{lex, Keyword, Token, TokenKind};
use crate::model::{PrimitiveType, SourceSpan};

/// Expression nesting deeper than this is reported as an error instead of recursing further.
const MAX_DEPTH: u32 = 200;

pub fn parse_compilation_unit(text: &str) -> CompilationUnit {
    let lexed = lex(text);
    let mut p = Parser {
        text,
        tokens: &lexed.tokens,
        pos: 0,
        errors: Vec::new(),
        depth: 0,
    };
    for e in &lexed.errors {
        p.errors.push(ParseError {
            offset: e.offset,
            message: e.message.to_string(),
        });
    }
    let mut unit = p.compilation_unit();
    unit.errors = p.errors;
    unit
}

struct Parser<'a> {
    text: &'a str,
    tokens: &'a [Token],
    pos: usize,
    errors: Vec<ParseError>,
    depth: u32,
}

/// Sentinel for "give up on this construct"; the error has been recorded.
struct Bail;

type PResult<T> = Result<T, Bail>;

fn primitive_keyword(k: Option<Keyword>) -> Option<Option<PrimitiveType>> {
    Some(Some(match k? {
        Keyword::Boolean => PrimitiveType::Boolean,
        Keyword::Char => PrimitiveType::Char,
        Keyword::Byte => PrimitiveType::Byte,
        Keyword::Short => PrimitiveType::Short,
        Keyword::Int => PrimitiveType::Int,
        Keyword::Float => PrimitiveType::Float,
        Keyword::Long => PrimitiveType::Long,
        Keyword::Double => PrimitiveType::Double,
        Keyword::Void => return Some(None),
        _ => return None,
    }))
}

fn modifier_keyword(k: Keyword) -> Option<u32> {
    Some(match k {
        Keyword::Public => modifier::PUBLIC,
        Keyword::Protected => modifier::PROTECTED,
        Keyword::Private => modifier::PRIVATE,
        Keyword::Static => modifier::STATIC,
        Keyword::Final => modifier::FINAL,
        Keyword::Abstract => modifier::ABSTRACT,
        Keyword::Native => modifier::NATIVE,
        Keyword::Synchronized => modifier::SYNCHRONIZED,
        Keyword::Transient => modifier::TRANSIENT,
        Keyword::Volatile => modifier::VOLATILE,
        Keyword::Strictfp => modifier::STRICTFP,
        Keyword::Default => modifier::DEFAULT,
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    // ------------------------------------------------------------------ token cursor

    fn tok(&self, n: usize) -> &Token {
        let i = (self.pos + n).min(self.tokens.len() - 1);
        &self.tokens[i]
    }

    fn cur(&self) -> &Token {
        self.tok(0)
    }

    fn kind(&self, n: usize) -> TokenKind {
        self.tok(n).kind
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.cur().kind == kind
    }

    fn at_kw(&self, k: Keyword) -> bool {
        self.cur().keyword == Some(k)
    }

    fn at_eof(&self) -> bool {
        self.at(TokenKind::Eof)
    }

    fn token_text(&self, t: &Token) -> &'a str {
        &self.text[t.start as usize..t.end as usize]
    }

    fn is_ident_text(&self, n: usize, text: &str) -> bool {
        let t = self.tok(n);
        t.kind == TokenKind::Identifier && self.token_text(t) == text
    }

    fn bump(&mut self) -> Token {
        let t = *self.cur();
        if t.kind != TokenKind::Eof {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, k: Keyword) -> bool {
        if self.at_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn error_here(&mut self, message: impl Into<String>) {
        let offset = self.cur().start;
        // One error per position is enough; recovery may revisit the same token.
        if self.errors.last().is_some_and(|e| e.offset == offset) {
            return;
        }
        self.errors.push(ParseError {
            offset,
            message: message.into(),
        });
    }

    fn expect(&mut self, kind: TokenKind, what: &str) -> PResult<Token> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            self.error_here(format!("expected {what}"));
            Err(Bail)
        }
    }

    /// Identifiers, plus contextual keywords that lex as identifiers anyway, plus `_`.
    fn at_ident(&self) -> bool {
        self.at(TokenKind::Identifier) || self.at_kw(Keyword::Underscore)
    }

    fn ident(&mut self) -> PResult<Ident> {
        if self.at_ident() {
            let t = self.bump();
            Ok(Ident {
                name: Name::new(self.token_text(&t)),
                span: SourceSpan {
                    start: t.start,
                    end: t.end,
                },
            })
        } else {
            self.error_here("expected identifier");
            Err(Bail)
        }
    }

    fn span_from(&self, start: u32) -> SourceSpan {
        let end = if self.pos == 0 {
            start
        } else {
            self.tokens[self.pos - 1].end
        };
        SourceSpan {
            start,
            end: end.max(start),
        }
    }

    /// Index of the token closing the bracket opened at `self.pos + n`, if balanced.
    fn matching_close(&self, n: usize) -> Option<usize> {
        let mut stack: Vec<TokenKind> = Vec::new();
        let mut i = self.pos + n;
        while i < self.tokens.len() {
            let k = self.tokens[i].kind;
            match k {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => stack.push(k),
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    let open = match k {
                        TokenKind::RParen => TokenKind::LParen,
                        TokenKind::RBracket => TokenKind::LBracket,
                        _ => TokenKind::LBrace,
                    };
                    // Tolerate stray closers of other kinds: unwind to the matching opener.
                    if stack.contains(&open) {
                        while let Some(top) = stack.pop() {
                            if top == open {
                                break;
                            }
                        }
                    } else if stack.is_empty() {
                        return None;
                    }
                    if stack.is_empty() {
                        return Some(i);
                    }
                }
                TokenKind::Eof => return None,
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// Skips the bracketed group starting at the current token (which must be an opener).
    fn skip_balanced(&mut self) -> PResult<()> {
        match self.matching_close(0) {
            Some(close) => {
                self.pos = close + 1;
                Ok(())
            }
            None => {
                self.error_here("unbalanced brackets");
                self.pos = self.tokens.len() - 1;
                Err(Bail)
            }
        }
    }

    /// Error recovery inside a class body: skip to just after the next `;` at bracket depth 0, or
    /// past a `{...}` group, or stop before a `}` that closes the body.
    fn recover_member(&mut self) {
        loop {
            match self.kind(0) {
                TokenKind::Eof | TokenKind::RBrace => return,
                TokenKind::Semicolon => {
                    self.bump();
                    return;
                }
                TokenKind::LBrace => {
                    if self.skip_balanced().is_err() {
                        return;
                    }
                    return;
                }
                TokenKind::LParen | TokenKind::LBracket => {
                    if self.skip_balanced().is_err() {
                        return;
                    }
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    // ------------------------------------------------------------------ compilation unit

    fn compilation_unit(&mut self) -> CompilationUnit {
        let mut unit = CompilationUnit::default();
        let mut pending: Option<Modifiers> = None;
        // Package declaration (possibly annotated).
        let mods = self.modifiers();
        if self.at_kw(Keyword::Package) {
            self.bump();
            if let Ok(name) = self.qualified_name() {
                unit.package = Some(PackageDecl {
                    annotations: mods.annotations,
                    name,
                });
            }
            if !self.eat(TokenKind::Semicolon) {
                self.error_here("expected ';'");
            }
        } else {
            pending = Some(mods);
        }
        // Imports.
        if pending
            .as_ref()
            .is_none_or(|m| m.flags == 0 && m.annotations.is_empty())
        {
            pending = None;
            while self.at_kw(Keyword::Import) || self.at(TokenKind::Semicolon) {
                if self.eat(TokenKind::Semicolon) {
                    continue;
                }
                self.bump();
                match self.import_rest() {
                    Ok(i) => unit.imports.push(i),
                    Err(Bail) => self.recover_member(),
                }
            }
        }
        // Type declarations (or a module declaration).
        loop {
            let mods = match pending.take() {
                Some(m) => m,
                None => {
                    if self.at_eof() {
                        break;
                    }
                    if self.eat(TokenKind::Semicolon) {
                        continue;
                    }
                    self.modifiers()
                }
            };
            if (self.is_ident_text(0, "open") && self.is_ident_text(1, "module"))
                || self.is_ident_text(0, "module")
            {
                let is_open = self.is_ident_text(0, "open");
                if is_open {
                    self.bump();
                }
                self.bump();
                match self.module_decl_rest(is_open) {
                    Ok(m) => unit.module = Some(m),
                    Err(Bail) => {
                        while !self.at_eof() && !self.at(TokenKind::LBrace) {
                            self.bump();
                        }
                        if self.at(TokenKind::LBrace) {
                            let _ = self.skip_balanced();
                        }
                    }
                }
                continue;
            }
            if let Some(kind) = self.at_type_decl_start() {
                match self.type_decl(mods, kind) {
                    Ok(t) => unit.types.push(t),
                    Err(Bail) => self.recover_member(),
                }
                continue;
            }
            if self.at_eof() {
                break;
            }
            if self.at_kw(Keyword::Import) {
                self.error_here("import after type declaration");
                self.recover_member();
                continue;
            }
            // Not a type declaration (e.g. members of an implicitly declared class): skip.
            self.error_here("expected a type declaration");
            if self.at(TokenKind::RBrace) {
                self.bump();
            } else {
                self.recover_member();
            }
        }
        unit
    }

    fn import_rest(&mut self) -> PResult<ImportDecl> {
        let kind = if self.eat_kw(Keyword::Static) {
            ImportKind::Static
        } else if self.is_ident_text(0, "module") && self.kind(1) == TokenKind::Identifier {
            self.bump();
            ImportKind::Module
        } else {
            ImportKind::Type
        };
        let mut name = vec![self.ident()?];
        let mut on_demand = false;
        while self.eat(TokenKind::Dot) {
            if self.eat(TokenKind::Star) {
                on_demand = true;
                break;
            }
            name.push(self.ident()?);
        }
        // `JavaParserUtil.semicolon` of PSI's import statement parser: a missing `;` is an error
        // on the statement, which is kept; parsing goes on at the next token.
        if !self.eat(TokenKind::Semicolon) {
            self.error_here("expected ';'");
        }
        Ok(ImportDecl {
            kind,
            name,
            on_demand,
        })
    }

    /// `name { directive* }` after `[open] module`.
    fn module_decl_rest(&mut self, is_open: bool) -> PResult<ModuleDecl> {
        let dotted = |name: Vec<Ident>| name.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(".");
        let name = dotted(self.qualified_name()?);
        self.expect(TokenKind::LBrace, "`{`")?;
        let mut module = ModuleDecl { name, is_open, ..ModuleDecl::default() };
        while !self.at_eof() && !self.at(TokenKind::RBrace) {
            let directive = if self.is_ident_text(0, "requires") {
                self.bump();
                let (mut is_transitive, mut is_static) = (false, false);
                // `transitive` is a modifier unless it is the module name (`requires transitive;`).
                loop {
                    if self.is_ident_text(0, "transitive") && !matches!(self.tok(1).kind, TokenKind::Semicolon | TokenKind::Dot) {
                        self.bump();
                        is_transitive = true;
                    } else if self.eat_kw(Keyword::Static) {
                        is_static = true;
                    } else {
                        break;
                    }
                }
                self.qualified_name().map(|n| module.requires.push(ModuleRequires { module: dotted(n), is_transitive, is_static }))
            } else if self.is_ident_text(0, "exports") {
                self.bump();
                self.qualified_name().and_then(|n| {
                    let mut to = Vec::new();
                    if self.is_ident_text(0, "to") {
                        self.bump();
                        to.push(dotted(self.qualified_name()?));
                        while self.eat(TokenKind::Comma) {
                            to.push(dotted(self.qualified_name()?));
                        }
                    }
                    module.exports.push(ModuleExports { package: dotted(n), to });
                    Ok(())
                })
            } else {
                // `opens`, `uses`, `provides`: not modeled.
                while !self.at_eof() && !self.at(TokenKind::Semicolon) && !self.at(TokenKind::RBrace) {
                    self.bump();
                }
                Ok(())
            };
            if directive.is_err() {
                while !self.at_eof() && !self.at(TokenKind::Semicolon) && !self.at(TokenKind::RBrace) {
                    self.bump();
                }
            }
            self.eat(TokenKind::Semicolon);
        }
        self.expect(TokenKind::RBrace, "`}`")?;
        Ok(module)
    }

    fn qualified_name(&mut self) -> PResult<Vec<Ident>> {
        let mut name = vec![self.ident()?];
        while self.at(TokenKind::Dot) && self.tok(1).kind == TokenKind::Identifier {
            self.bump();
            name.push(self.ident()?);
        }
        Ok(name)
    }

    // ------------------------------------------------------------------ modifiers & annotations

    /// Whether the contextual keyword at the current position is used as a modifier.
    fn contextual_modifier_follows(&self, n: usize) -> bool {
        let t = self.tok(n);
        match t.kind {
            TokenKind::At => true,
            TokenKind::Keyword => matches!(
                t.keyword,
                Some(
                    Keyword::Class
                        | Keyword::Interface
                        | Keyword::Abstract
                        | Keyword::Public
                        | Keyword::Protected
                        | Keyword::Private
                        | Keyword::Static
                        | Keyword::Final
                        | Keyword::Strictfp
                        | Keyword::Enum
                )
            ),
            TokenKind::Identifier => {
                matches!(self.token_text(t), "sealed" | "non" | "record" | "value")
            }
            _ => false,
        }
    }

    fn modifiers(&mut self) -> Modifiers {
        let mut m = Modifiers {
            deprecated_doc: self.cur().deprecated_doc,
            ..Default::default()
        };
        loop {
            let t = *self.cur();
            if t.kind == TokenKind::At && self.tok(1).keyword != Some(Keyword::Interface) {
                match self.annotation() {
                    Ok(a) => m.annotations.push(a),
                    Err(Bail) => break,
                }
                continue;
            }
            if let Some(flag) = t.keyword.and_then(modifier_keyword) {
                // `default` starts a switch label or annotation default elsewhere, never here.
                m.flags |= flag;
                self.bump();
                continue;
            }
            if t.kind == TokenKind::Identifier {
                let text = self.token_text(&t);
                if text == "sealed" && self.contextual_modifier_follows(1) {
                    m.flags |= modifier::SEALED;
                    self.bump();
                    continue;
                }
                if text == "non"
                    && self.kind(1) == TokenKind::Minus
                    && self.is_ident_text(2, "sealed")
                    && t.adjacent_to_next
                    && self.tok(1).adjacent_to_next
                {
                    m.flags |= modifier::NON_SEALED;
                    self.bump();
                    self.bump();
                    self.bump();
                    continue;
                }
                if text == "value"
                    && self.contextual_modifier_follows(1)
                    && !self.is_ident_text(1, "value")
                {
                    m.flags |= modifier::VALUE;
                    self.bump();
                    continue;
                }
            }
            break;
        }
        m
    }

    fn annotation(&mut self) -> PResult<AnnotationAst> {
        let start = self.expect(TokenKind::At, "'@'")?.start;
        // `@()`: IntelliJ's Java parser recovers with an annotation without a name reference
        // (the declaration stays; `javaClassWithEmptyAnnotationName.kt`).
        let name = if self.at(TokenKind::LParen) { Vec::new() } else { self.qualified_name()? };
        let mut arguments = Vec::new();
        if self.at(TokenKind::LParen) {
            self.bump();
            if !self.at(TokenKind::RParen) {
                if self.at_ident() && self.kind(1) == TokenKind::Eq {
                    loop {
                        let n = self.ident()?;
                        self.expect(TokenKind::Eq, "'='")?;
                        let value = self.expr()?;
                        arguments.push(AnnotationArgumentAst {
                            name: Some(n),
                            value,
                        });
                        if !self.eat(TokenKind::Comma) {
                            break;
                        }
                    }
                } else {
                    let value = self.expr()?;
                    arguments.push(AnnotationArgumentAst { name: None, value });
                }
            }
            self.expect(TokenKind::RParen, "')'")?;
        }
        Ok(AnnotationAst {
            name,
            arguments,
            span: self.span_from(start),
        })
    }

    fn annotations(&mut self) -> PResult<Vec<AnnotationAst>> {
        let mut out = Vec::new();
        while self.at(TokenKind::At) && self.tok(1).keyword != Some(Keyword::Interface) {
            out.push(self.annotation()?);
        }
        Ok(out)
    }

    // ------------------------------------------------------------------ type declarations

    fn at_type_decl_start(&self) -> Option<TypeDeclKind> {
        let t = self.cur();
        match t.keyword {
            Some(Keyword::Class) => Some(TypeDeclKind::Class),
            Some(Keyword::Interface) => Some(TypeDeclKind::Interface),
            Some(Keyword::Enum) => Some(TypeDeclKind::Enum),
            _ if t.kind == TokenKind::At && self.tok(1).keyword == Some(Keyword::Interface) => {
                Some(TypeDeclKind::Annotation)
            }
            _ if self.is_ident_text(0, "record")
                && self.kind(1) == TokenKind::Identifier
                && matches!(self.kind(2), TokenKind::LParen | TokenKind::Lt) =>
            {
                Some(TypeDeclKind::Record)
            }
            _ => None,
        }
    }

    fn type_decl(&mut self, modifiers: Modifiers, kind: TypeDeclKind) -> PResult<TypeDecl> {
        let start = self.cur().start;
        if kind == TypeDeclKind::Annotation {
            self.bump();
        }
        self.bump();
        let name = self.ident()?;
        let type_parameters = if self.at(TokenKind::Lt) {
            self.type_parameters()?
        } else {
            Vec::new()
        };
        let mut record_components = Vec::new();
        if kind == TypeDeclKind::Record {
            record_components = self.parameters()?;
        }
        let mut extends = Vec::new();
        let mut implements = Vec::new();
        let mut permits = None;
        loop {
            if self.eat_kw(Keyword::Extends) {
                extends.extend(self.type_list()?);
            } else if self.eat_kw(Keyword::Implements) {
                implements.extend(self.type_list()?);
            } else if self.is_ident_text(0, "permits") {
                self.bump();
                permits
                    .get_or_insert_with(Vec::new)
                    .extend(self.type_list()?);
            } else {
                break;
            }
        }
        let members = if self.eat(TokenKind::LBrace) {
            self.class_body(kind)
        } else {
            // Keep the header (PSI does too); the body is missing.
            self.error_here("expected '{'");
            Vec::new()
        };
        Ok(TypeDecl {
            kind,
            modifiers,
            name,
            type_parameters,
            extends,
            implements,
            permits,
            record_components,
            members,
            span: self.span_from(start),
        })
    }

    fn type_list(&mut self) -> PResult<Vec<TypeAst>> {
        let mut out = vec![self.type_required()?];
        while self.eat(TokenKind::Comma) {
            out.push(self.type_required()?);
        }
        Ok(out)
    }

    /// After `{`; consumes the closing `}`.
    fn class_body(&mut self, kind: TypeDeclKind) -> Vec<Member> {
        let mut members = Vec::new();
        if kind == TypeDeclKind::Enum {
            self.enum_constants(&mut members);
        }
        loop {
            if self.eat(TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                self.error_here("expected '}'");
                break;
            }
            let before = self.pos;
            if let Err(Bail) = self.member(kind, &mut members) {
                self.recover_member();
            }
            if self.pos == before {
                // No progress (e.g. a stray token recovery stopped at): drop it.
                self.error_here("unexpected token");
                self.bump();
            }
        }
        members
    }

    fn enum_constants(&mut self, members: &mut Vec<Member>) {
        loop {
            if self.eat(TokenKind::Semicolon) || self.at(TokenKind::RBrace) || self.at_eof() {
                return;
            }
            let start = self.cur().start;
            let save = self.pos;
            let modifiers = self.modifiers();
            // A member where a constant was expected (the `;` ending the constants is missing):
            // leave it to the member parser.
            let looks_like_constant = modifiers.flags == 0
                && self.at_ident()
                && matches!(
                    self.kind(1),
                    TokenKind::Comma
                        | TokenKind::Semicolon
                        | TokenKind::LParen
                        | TokenKind::LBrace
                        | TokenKind::RBrace
                );
            if !looks_like_constant && self.at_ident() {
                self.error_here("expected enum constant");
                self.pos = save;
                return;
            }
            if !self.at_ident() {
                // Not a constant: the member section started without `;` (an error), or garbage.
                self.error_here("expected enum constant");
                if modifiers.flags != 0 || !modifiers.annotations.is_empty() {
                    self.recover_member();
                }
                return;
            }
            let Ok(name) = self.ident() else { return };
            if self.at(TokenKind::LParen) && self.skip_balanced().is_err() {
                return;
            }
            if self.at(TokenKind::LBrace) && self.skip_balanced().is_err() {
                return;
            }
            members.push(Member::EnumConstant(EnumConstantDecl {
                modifiers,
                name,
                span: self.span_from(start),
            }));
            if !self.eat(TokenKind::Comma) {
                if !self.eat(TokenKind::Semicolon) && !self.at(TokenKind::RBrace) {
                    self.error_here("expected ',', ';' or '}'");
                }
                return;
            }
        }
    }

    fn member(&mut self, kind: TypeDeclKind, members: &mut Vec<Member>) -> PResult<()> {
        if self.eat(TokenKind::Semicolon) {
            return Ok(());
        }
        // Initializer blocks.
        if self.at(TokenKind::LBrace) {
            return self.skip_balanced();
        }
        if self.at_kw(Keyword::Static) && self.kind(1) == TokenKind::LBrace {
            self.bump();
            return self.skip_balanced();
        }
        let start = self.cur().start;
        let modifiers = self.modifiers();
        if let Some(k) = self.at_type_decl_start() {
            members.push(Member::Type(self.type_decl(modifiers, k)?));
            return Ok(());
        }
        let type_parameters = if self.at(TokenKind::Lt) {
            self.type_parameters()?
        } else {
            Vec::new()
        };
        // Constructor: `Name (`; compact canonical constructor: `Name {` in a record.
        if self.at_ident() && self.kind(1) == TokenKind::LParen {
            let name = self.ident()?;
            let parameters = self.parameters()?;
            self.method_rest(
                modifiers,
                type_parameters,
                None,
                name,
                parameters,
                false,
                start,
                members,
            )?;
            return Ok(());
        }
        if kind == TypeDeclKind::Record && self.at_ident() && self.kind(1) == TokenKind::LBrace {
            let name = self.ident()?;
            self.method_rest(
                modifiers,
                type_parameters,
                None,
                name,
                Vec::new(),
                true,
                start,
                members,
            )?;
            return Ok(());
        }
        let ty = self.type_required()?;
        let name = self.ident()?;
        if self.at(TokenKind::LParen) {
            let parameters = self.parameters()?;
            return self.method_rest(
                modifiers,
                type_parameters,
                Some(ty),
                name,
                parameters,
                false,
                start,
                members,
            );
        }
        if !type_parameters.is_empty() {
            self.error_here("expected '('");
            return Err(Bail);
        }
        // Field declarators.
        let mut name = name;
        loop {
            let ty = self.declarator_dims(ty.clone())?;
            let initializer = if self.eat(TokenKind::Eq) {
                Some(self.variable_initializer()?)
            } else {
                None
            };
            members.push(Member::Field(FieldDecl {
                modifiers: modifiers.clone(),
                ty,
                name,
                initializer,
                span: self.span_from(start),
            }));
            if self.eat(TokenKind::Comma) {
                name = self.ident()?;
                continue;
            }
            if !self.eat(TokenKind::Semicolon) {
                self.error_here("expected ';'");
            }
            return Ok(());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn method_rest(
        &mut self,
        modifiers: Modifiers,
        type_parameters: Vec<TypeParameterAst>,
        return_type: Option<TypeAst>,
        name: Ident,
        parameters: Vec<ParameterAst>,
        is_compact_constructor: bool,
        start: u32,
        members: &mut Vec<Member>,
    ) -> PResult<()> {
        let return_type = match return_type {
            Some(t) => Some(self.declarator_dims(t)?),
            None => None,
        };
        if self.eat_kw(Keyword::Throws) {
            self.type_list()?;
        }
        let mut default_value = None;
        if self.at_kw(Keyword::Default) {
            self.bump();
            default_value = Some(self.expr()?);
        }
        let has_body = if self.at(TokenKind::LBrace) {
            self.skip_balanced()?;
            true
        } else {
            if !self.eat(TokenKind::Semicolon) {
                // Keep the method; recovery continues with the next member.
                self.error_here("expected ';' or method body");
            }
            false
        };
        members.push(Member::Method(MethodDecl {
            modifiers,
            type_parameters,
            return_type,
            name,
            parameters,
            is_compact_constructor,
            default_value,
            has_body,
            span: self.span_from(start),
        }));
        Ok(())
    }

    /// Dimensions after a declarator (`int a[]`, `int m()[]`): JLS 10.2 makes them the outermost
    /// array levels.
    fn declarator_dims(&mut self, ty: TypeAst) -> PResult<TypeAst> {
        let dims = self.dims()?;
        Ok(wrap_dims(ty, dims))
    }

    fn variable_initializer(&mut self) -> PResult<Expr> {
        self.expr()
    }

    fn type_parameters(&mut self) -> PResult<Vec<TypeParameterAst>> {
        self.expect(TokenKind::Lt, "'<'")?;
        let mut out = Vec::new();
        loop {
            let annotations = self.annotations()?;
            let name = self.ident()?;
            let mut bounds = Vec::new();
            if self.eat_kw(Keyword::Extends) {
                bounds.push(self.type_required()?);
                while self.eat(TokenKind::Amp) {
                    bounds.push(self.type_required()?);
                }
            }
            out.push(TypeParameterAst {
                annotations,
                name,
                bounds,
            });
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::Gt, "'>'")?;
        Ok(out)
    }

    /// `( params )`. Receiver parameters (`Foo this`, `Outer.this`) are dropped, as in PSI.
    fn parameters(&mut self) -> PResult<Vec<ParameterAst>> {
        self.expect(TokenKind::LParen, "'('")?;
        let mut out = Vec::new();
        if self.eat(TokenKind::RParen) {
            return Ok(out);
        }
        loop {
            let start = self.cur().start;
            let modifiers = self.modifiers();
            // The PSI parser also takes a wildcard as the type of a parameter (`void foo(? extends
            // String x)`, not valid Java); the Java model converts it to its bound.
            let mut ty = self.type_or_wildcard()?;
            let mut is_varargs = false;
            // `Type @A ... name`: annotations before the ellipsis annotate the vararg level.
            let save = self.pos;
            let vararg_annotations = self.annotations()?;
            if self.eat(TokenKind::Ellipsis) {
                is_varargs = true;
                ty = TypeAst::Array {
                    component: Box::new(ty),
                    annotations: vararg_annotations,
                };
            } else {
                self.pos = save;
            }
            if self.at_kw(Keyword::This) {
                self.bump();
            } else if self.at_ident()
                && self.kind(1) == TokenKind::Dot
                && self.tok(2).keyword == Some(Keyword::This)
            {
                self.bump();
                self.bump();
                self.bump();
            } else {
                let name = self.ident()?;
                let ty = self.declarator_dims(ty)?;
                out.push(ParameterAst {
                    modifiers,
                    ty,
                    is_varargs,
                    name,
                    span: self.span_from(start),
                });
            }
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        Ok(out)
    }

    // ------------------------------------------------------------------ types

    fn type_required(&mut self) -> PResult<TypeAst> {
        match self.ty()? {
            Some(t) => Ok(t),
            None => {
                self.error_here("expected type");
                Err(Bail)
            }
        }
    }

    /// `Annotation* (PrimitiveType | ClassType) Dims?`. `Ok(None)` (position restored) when not
    /// at a type; `Err` after a partial type (error recorded).
    fn ty(&mut self) -> PResult<Option<TypeAst>> {
        let save = self.pos;
        let annotations = self.annotations()?;
        let start = self.cur().start;
        let base = if let Some(p) = primitive_keyword(self.cur().keyword) {
            self.bump();
            TypeAst::Primitive {
                ty: p,
                annotations,
                span: self.span_from(start),
            }
        } else if self.at_ident() || self.at_kw(Keyword::Underscore) {
            let mut parts = Vec::new();
            let mut part_annotations = annotations;
            loop {
                let name = self.ident()?;
                let type_arguments = if self.at(TokenKind::Lt) {
                    Some(self.type_arguments()?)
                } else {
                    None
                };
                parts.push(TypePart {
                    annotations: std::mem::take(&mut part_annotations),
                    name,
                    type_arguments,
                });
                // `.` Annotation* Identifier continues the type (not `.class`, `.this`, `...`).
                if self.at(TokenKind::Dot) {
                    let save_dot = self.pos;
                    let errors = self.errors.len();
                    self.bump();
                    if let Ok(annotations) = self.annotations() {
                        if self.at(TokenKind::Identifier) {
                            part_annotations = annotations;
                            continue;
                        }
                    }
                    self.errors.truncate(errors);
                    self.pos = save_dot;
                }
                break;
            }
            TypeAst::Class {
                parts,
                span: self.span_from(start),
            }
        } else {
            self.pos = save;
            return Ok(None);
        };
        let dims = self.dims()?;
        Ok(Some(wrap_dims(base, dims)))
    }

    /// `(Annotation* [ ])*`; annotations not followed by `[` are left unconsumed.
    fn dims(&mut self) -> PResult<Vec<Vec<AnnotationAst>>> {
        let mut dims = Vec::new();
        loop {
            let save = self.pos;
            let annotations = self.annotations()?;
            if self.at(TokenKind::LBracket) && self.kind(1) == TokenKind::RBracket {
                self.bump();
                self.bump();
                dims.push(annotations);
            } else {
                self.pos = save;
                return Ok(dims);
            }
        }
    }

    /// A type, or a wildcard `Annotation* ? [extends | super Type]`.
    fn type_or_wildcard(&mut self) -> PResult<TypeAst> {
        let start = self.cur().start;
        let save = self.pos;
        let annotations = self.annotations()?;
        if !self.eat(TokenKind::Question) {
            self.pos = save;
            return self.type_required();
        }
        let bound = if self.eat_kw(Keyword::Extends) {
            Some((true, Box::new(self.type_required()?)))
        } else if self.eat_kw(Keyword::Super) {
            Some((false, Box::new(self.type_required()?)))
        } else {
            None
        };
        Ok(TypeAst::Wildcard {
            annotations,
            bound,
            span: self.span_from(start),
        })
    }

    fn type_arguments(&mut self) -> PResult<Vec<TypeAst>> {
        self.expect(TokenKind::Lt, "'<'")?;
        let mut out = Vec::new();
        if self.eat(TokenKind::Gt) {
            return Ok(out);
        }
        loop {
            out.push(self.type_or_wildcard()?);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::Gt, "'>'")?;
        Ok(out)
    }

    // ------------------------------------------------------------------ expressions

    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.error_here("expression nesting too deep");
            return Err(Bail);
        }
        Ok(())
    }

    fn expr(&mut self) -> PResult<Expr> {
        self.enter()?;
        let r = self.expr_inner();
        self.depth -= 1;
        r
    }

    fn expr_inner(&mut self) -> PResult<Expr> {
        // Lambdas: `x ->`, `(...) ->`.
        if self.at_ident() && self.kind(1) == TokenKind::Arrow {
            self.bump();
            self.bump();
            self.lambda_body()?;
            return Ok(Expr::Other);
        }
        if self.at(TokenKind::LParen) {
            if let Some(close) = self.matching_close(0) {
                if self
                    .tokens
                    .get(close + 1)
                    .is_some_and(|t| t.kind == TokenKind::Arrow)
                {
                    self.pos = close + 2;
                    self.lambda_body()?;
                    return Ok(Expr::Other);
                }
            }
        }
        if self.at(TokenKind::LBrace) {
            return self.array_initializer();
        }
        let lhs = self.conditional()?;
        // Assignment (only in odd initializers like `int a = b = 1`).
        if self.at(TokenKind::Eq) || self.at(TokenKind::AssignOp) || self.at_shift_assign() {
            while !self.at(TokenKind::Eq) && !self.at(TokenKind::AssignOp) {
                self.bump();
            }
            self.bump();
            self.expr()?;
            return Ok(Expr::Other);
        }
        Ok(lhs)
    }

    fn at_shift_assign(&self) -> bool {
        // `>>=` / `>>>=` lex as `>` `>` (`>`) `>=`... i.e. `>` tokens followed by `=` adjacent.
        if !self.at(TokenKind::Gt) || !self.cur().adjacent_to_next {
            return false;
        }
        let mut n = 1;
        while self.kind(n) == TokenKind::Gt && self.tok(n).adjacent_to_next && n < 3 {
            n += 1;
        }
        n >= 2 && self.kind(n) == TokenKind::Eq
    }

    fn lambda_body(&mut self) -> PResult<()> {
        if self.at(TokenKind::LBrace) {
            self.skip_balanced()
        } else {
            self.expr().map(|_| ())
        }
    }

    fn array_initializer(&mut self) -> PResult<Expr> {
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut elements = Vec::new();
        loop {
            if self.eat(TokenKind::RBrace) {
                break;
            }
            elements.push(self.expr()?);
            if !self.eat(TokenKind::Comma) {
                self.expect(TokenKind::RBrace, "'}'")?;
                break;
            }
        }
        Ok(Expr::ArrayInit(elements))
    }

    fn conditional(&mut self) -> PResult<Expr> {
        let cond = self.binary(0)?;
        if self.eat(TokenKind::Question) {
            let then = self.expr()?;
            self.expect(TokenKind::Colon, "':'")?;
            let otherwise = self.expr()?;
            return Ok(Expr::Conditional(
                Box::new(cond),
                Box::new(then),
                Box::new(otherwise),
            ));
        }
        Ok(cond)
    }

    /// The binary operator at the current position with its precedence level and token count.
    fn binary_op(&self) -> Option<(BinaryOp, u8, usize)> {
        use BinaryOp::*;
        let t = self.cur();
        Some(match t.kind {
            TokenKind::BarBar => (Or, 1, 1),
            TokenKind::AmpAmp => (And, 2, 1),
            TokenKind::Bar => (BitOr, 3, 1),
            TokenKind::Caret => (BitXor, 4, 1),
            TokenKind::Amp => (BitAnd, 5, 1),
            TokenKind::EqEq => (Eq, 6, 1),
            TokenKind::BangEq => (Ne, 6, 1),
            TokenKind::Lt => (Lt, 7, 1),
            TokenKind::LtEq => (Le, 7, 1),
            TokenKind::Gt => {
                if self.at_shift_assign() {
                    return None;
                }
                let adj = |n: usize| self.tok(n).adjacent_to_next;
                if adj(0) && self.kind(1) == TokenKind::Gt {
                    if adj(1) && self.kind(2) == TokenKind::Gt {
                        (UShr, 8, 3)
                    } else {
                        (Shr, 8, 2)
                    }
                } else if adj(0) && self.kind(1) == TokenKind::Eq {
                    (Ge, 7, 2)
                } else {
                    (Gt, 7, 1)
                }
            }
            TokenKind::LtLt => (Shl, 8, 1),
            TokenKind::Plus => (Add, 9, 1),
            TokenKind::Minus => (Sub, 9, 1),
            TokenKind::Star => (Mul, 10, 1),
            TokenKind::Slash => (Div, 10, 1),
            TokenKind::Percent => (Rem, 10, 1),
            _ => return None,
        })
    }

    /// Precedence climbing; equal-precedence operators are collected into one flat chain so that
    /// long concatenations do not nest.
    fn binary(&mut self, min_level: u8) -> PResult<Expr> {
        self.enter()?;
        let r = self.binary_inner(min_level);
        self.depth -= 1;
        r
    }

    fn binary_inner(&mut self, min_level: u8) -> PResult<Expr> {
        let mut lhs = self.unary()?;
        loop {
            // `instanceof` binds at the relational level and is never constant.
            if self.at_kw(Keyword::Instanceof) && min_level < 7 {
                self.bump();
                self.eat_kw(Keyword::Final);
                self.type_required()?;
                if self.at(TokenKind::LParen) {
                    self.skip_balanced()?;
                }
                if self.at_ident() {
                    self.bump();
                }
                lhs = Expr::Other;
                continue;
            }
            let Some((_, level, _)) = self.binary_op() else {
                break;
            };
            if level <= min_level {
                break;
            }
            let mut rest = Vec::new();
            while let Some((op2, level2, len2)) = self.binary_op() {
                if level2 != level {
                    break;
                }
                for _ in 0..len2 {
                    self.bump();
                }
                let rhs = self.binary(level)?;
                rest.push((op2, rhs));
            }
            lhs = Expr::Binary {
                first: Box::new(lhs),
                rest,
            };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Expr> {
        self.enter()?;
        let r = self.unary_inner();
        self.depth -= 1;
        r
    }

    fn unary_inner(&mut self) -> PResult<Expr> {
        let op = match self.kind(0) {
            TokenKind::Plus => Some(UnaryOp::Plus),
            TokenKind::Minus => Some(UnaryOp::Minus),
            TokenKind::Tilde => Some(UnaryOp::BitNot),
            TokenKind::Bang => Some(UnaryOp::Not),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            return Ok(Expr::Unary(op, Box::new(self.unary()?)));
        }
        if self.at(TokenKind::PlusPlus) || self.at(TokenKind::MinusMinus) {
            self.bump();
            self.unary()?;
            return Ok(Expr::Other);
        }
        if self.at(TokenKind::LParen) {
            if let Some(cast) = self.try_cast()? {
                return Ok(cast);
            }
        }
        self.postfix()
    }

    /// `( Type ) operand` per javac's paren analysis: a primitive type cast takes any unary
    /// operand; a reference type cast only one that cannot be a binary operator's right side.
    fn try_cast(&mut self) -> PResult<Option<Expr>> {
        let save = self.pos;
        let errors = self.errors.len();
        self.bump();
        let ty = match self.ty() {
            Ok(Some(t)) => t,
            _ => {
                self.errors.truncate(errors);
                self.pos = save;
                return Ok(None);
            }
        };
        // Intersection casts `(A & B)`.
        while self.at(TokenKind::Amp) {
            self.bump();
            match self.ty() {
                Ok(Some(_)) => {}
                _ => {
                    self.errors.truncate(errors);
                    self.pos = save;
                    return Ok(None);
                }
            }
        }
        if !self.at(TokenKind::RParen) {
            self.errors.truncate(errors);
            self.pos = save;
            return Ok(None);
        }
        let is_primitive = matches!(ty, TypeAst::Primitive { .. });
        let next = *self.tok(1);
        let castable = match next.kind {
            TokenKind::Identifier
            | TokenKind::IntLiteral
            | TokenKind::LongLiteral
            | TokenKind::FloatLiteral
            | TokenKind::DoubleLiteral
            | TokenKind::CharLiteral
            | TokenKind::StringLiteral
            | TokenKind::TextBlock
            | TokenKind::LParen
            | TokenKind::Bang
            | TokenKind::Tilde
            | TokenKind::At => true,
            TokenKind::Keyword => !matches!(next.keyword, Some(Keyword::Instanceof)),
            TokenKind::Plus | TokenKind::Minus | TokenKind::PlusPlus | TokenKind::MinusMinus => {
                is_primitive
            }
            _ => false,
        };
        if !castable {
            self.errors.truncate(errors);
            self.pos = save;
            return Ok(None);
        }
        self.bump();
        // A cast operand may be a lambda: `(Runnable) () -> {}`.
        let operand = if self.at(TokenKind::LParen)
            && self.matching_close(0).is_some_and(|c| {
                self.tokens
                    .get(c + 1)
                    .is_some_and(|t| t.kind == TokenKind::Arrow)
            })
            || (self.at_ident() && self.kind(1) == TokenKind::Arrow)
        {
            self.expr()?
        } else {
            self.unary()?
        };
        Ok(Some(Expr::Cast(ty, Box::new(operand))))
    }

    fn literal(&mut self, kind: LiteralKind) -> Expr {
        let t = self.bump();
        Expr::Literal {
            kind,
            span: SourceSpan {
                start: t.start,
                end: t.end,
            },
        }
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        // Any selector, call, index, method reference or postfix operator yields a non-constant.
        loop {
            match self.kind(0) {
                TokenKind::Dot => {
                    self.bump();
                    if self.at(TokenKind::Lt) {
                        self.type_arguments()?;
                    }
                    if self.eat_kw(Keyword::New) {
                        self.creator_rest()?;
                    } else if self.at_ident()
                        || self.at_kw(Keyword::This)
                        || self.at_kw(Keyword::Super)
                        || self.at_kw(Keyword::Class)
                    {
                        self.bump();
                        if self.at(TokenKind::LParen) {
                            self.skip_balanced()?;
                        }
                    } else {
                        self.error_here("expected member name");
                        return Err(Bail);
                    }
                    e = Expr::Other;
                }
                TokenKind::LBracket => {
                    self.skip_balanced()?;
                    e = Expr::Other;
                }
                TokenKind::PlusPlus | TokenKind::MinusMinus => {
                    self.bump();
                    e = Expr::Other;
                }
                TokenKind::ColonColon => {
                    self.bump();
                    if self.at(TokenKind::Lt) {
                        self.type_arguments()?;
                    }
                    if !self.eat_kw(Keyword::New) {
                        self.ident()?;
                    }
                    e = Expr::Other;
                }
                _ => return Ok(e),
            }
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        let t = *self.cur();
        match t.kind {
            TokenKind::IntLiteral => Ok(self.literal(LiteralKind::Int)),
            TokenKind::LongLiteral => Ok(self.literal(LiteralKind::Long)),
            TokenKind::FloatLiteral => Ok(self.literal(LiteralKind::Float)),
            TokenKind::DoubleLiteral => Ok(self.literal(LiteralKind::Double)),
            TokenKind::CharLiteral => Ok(self.literal(LiteralKind::Char)),
            TokenKind::StringLiteral => Ok(self.literal(LiteralKind::String)),
            TokenKind::TextBlock => Ok(self.literal(LiteralKind::TextBlock)),
            TokenKind::LParen => {
                self.bump();
                let inner = self.expr()?;
                self.expect(TokenKind::RParen, "')'")?;
                Ok(Expr::Paren(Box::new(inner)))
            }
            TokenKind::LBrace => self.array_initializer(),
            TokenKind::At => Ok(Expr::Annotation(Box::new(self.annotation()?))),
            TokenKind::Identifier => self.name_primary(),
            TokenKind::Keyword => match t.keyword {
                Some(Keyword::True) => Ok(self.literal(LiteralKind::True)),
                Some(Keyword::False) => Ok(self.literal(LiteralKind::False)),
                Some(Keyword::Null) => Ok(self.literal(LiteralKind::Null)),
                Some(Keyword::Underscore) => self.name_primary(),
                Some(Keyword::This) | Some(Keyword::Super) => {
                    self.bump();
                    if self.at(TokenKind::LParen) {
                        self.skip_balanced()?;
                    }
                    Ok(Expr::Other)
                }
                Some(Keyword::New) => {
                    self.bump();
                    self.creator_rest()?;
                    Ok(Expr::Other)
                }
                Some(Keyword::Switch) => {
                    self.bump();
                    if self.at(TokenKind::LParen) {
                        self.skip_balanced()?;
                    }
                    if self.at(TokenKind::LBrace) {
                        self.skip_balanced()?;
                    }
                    Ok(Expr::Other)
                }
                k if primitive_keyword(k).is_some() => {
                    // `int.class`, `int[].class`, `int[]::new`.
                    let start = t.start;
                    let p = primitive_keyword(k).flatten();
                    self.bump();
                    let dims = self.dims()?;
                    let ty = wrap_dims(
                        TypeAst::Primitive {
                            ty: p,
                            annotations: Vec::new(),
                            span: self.span_from(start),
                        },
                        dims,
                    );
                    if self.at(TokenKind::Dot) && self.tok(1).keyword == Some(Keyword::Class) {
                        self.bump();
                        self.bump();
                        return Ok(Expr::ClassLiteral(ty));
                    }
                    if self.at(TokenKind::ColonColon) {
                        return Ok(Expr::Other);
                    }
                    self.error_here("expected '.class'");
                    Err(Bail)
                }
                _ => {
                    self.error_here("expected expression");
                    Err(Bail)
                }
            },
            _ => {
                self.error_here("expected expression");
                Err(Bail)
            }
        }
    }

    /// `a.b.c`, `a.b.C.class`, `C[].class`, `a.b(...)`, `C<T>::m`.
    fn name_primary(&mut self) -> PResult<Expr> {
        let start = self.cur().start;
        let mut parts = vec![self.ident()?];
        loop {
            if self.at(TokenKind::Dot) && (self.kind(1) == TokenKind::Identifier) {
                self.bump();
                parts.push(self.ident()?);
                continue;
            }
            break;
        }
        // Class literal.
        if self.at(TokenKind::Dot) && self.tok(1).keyword == Some(Keyword::Class) {
            self.bump();
            self.bump();
            return Ok(Expr::ClassLiteral(class_type_from_parts(
                parts,
                self.span_from(start),
            )));
        }
        if self.at(TokenKind::LBracket) && self.kind(1) == TokenKind::RBracket {
            let dims = self.dims()?;
            let ty = wrap_dims(class_type_from_parts(parts, self.span_from(start)), dims);
            if self.at(TokenKind::Dot) && self.tok(1).keyword == Some(Keyword::Class) {
                self.bump();
                self.bump();
                return Ok(Expr::ClassLiteral(ty));
            }
            if self.at(TokenKind::ColonColon) {
                return Ok(Expr::Other);
            }
            self.error_here("expected '.class'");
            return Err(Bail);
        }
        // Method call.
        if self.at(TokenKind::LParen) {
            self.skip_balanced()?;
            return Ok(Expr::Other);
        }
        // Generic type before `::` (`List<String>::size`).
        if self.at(TokenKind::Lt) {
            let save = self.pos;
            let errors = self.errors.len();
            if self.type_arguments().is_ok() && self.at(TokenKind::ColonColon) {
                return Ok(Expr::Other);
            }
            self.errors.truncate(errors);
            self.pos = save;
        }
        Ok(Expr::Name(parts))
    }

    /// After `new`: `[TypeArgs] Type (Args [Body] | Dims [ArrayInit])`.
    fn creator_rest(&mut self) -> PResult<()> {
        if self.at(TokenKind::Lt) {
            self.type_arguments()?;
        }
        self.annotations()?;
        if primitive_keyword(self.cur().keyword).is_some() {
            self.bump();
        } else {
            // Class type, possibly with a diamond.
            loop {
                self.annotations()?;
                self.ident()?;
                if self.at(TokenKind::Lt) {
                    self.type_arguments()?;
                }
                if self.at(TokenKind::Dot) {
                    self.bump();
                    continue;
                }
                break;
            }
        }
        if self.at(TokenKind::LParen) {
            self.skip_balanced()?;
            if self.at(TokenKind::LBrace) {
                self.skip_balanced()?;
            }
            return Ok(());
        }
        let mut any_dims = false;
        loop {
            self.annotations()?;
            if self.at(TokenKind::LBracket) {
                self.skip_balanced()?;
                any_dims = true;
            } else {
                break;
            }
        }
        if !any_dims {
            self.error_here("expected '(' or '['");
            return Err(Bail);
        }
        if self.at(TokenKind::LBrace) {
            self.skip_balanced()?;
        }
        Ok(())
    }
}

fn wrap_dims(ty: TypeAst, dims: Vec<Vec<AnnotationAst>>) -> TypeAst {
    // The leftmost `[]` is the outermost array level.
    dims.into_iter()
        .rev()
        .fold(ty, |component, annotations| TypeAst::Array {
            component: Box::new(component),
            annotations,
        })
}

fn class_type_from_parts(parts: Vec<Ident>, span: SourceSpan) -> TypeAst {
    TypeAst::Class {
        parts: parts
            .into_iter()
            .map(|name| TypePart {
                annotations: Vec::new(),
                name,
                type_arguments: None,
            })
            .collect(),
        span,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(src: &str) -> CompilationUnit {
        let u = parse_compilation_unit(src);
        assert!(u.errors.is_empty(), "{:?}", u.errors);
        u
    }

    #[test]
    fn module_declaration() {
        let u = parse_ok(
            "@Deprecated open module com.example.app {\n  requires transitive java.naming;\n  requires static transitive;\n  requires kotlin.stdlib;\n  exports com.example.api;\n  exports com.example.impl to com.example.test, other;\n  opens com.example.impl;\n  uses com.example.Spi;\n  provides com.example.Spi with com.example.impl.SpiImpl;\n}\n",
        );
        let m = u.module.expect("module declaration");
        assert_eq!(m.name, "com.example.app");
        assert!(m.is_open);
        let requires: Vec<_> = m.requires.iter().map(|r| (r.module.as_str(), r.is_transitive, r.is_static)).collect();
        assert_eq!(requires, [("java.naming", true, false), ("transitive", false, true), ("kotlin.stdlib", false, false)]);
        let exports: Vec<_> = m.exports.iter().map(|e| (e.package.as_str(), e.to.clone())).collect();
        assert_eq!(exports, [("com.example.api", vec![]), ("com.example.impl", vec!["com.example.test".to_string(), "other".to_string()])]);
        assert!(u.types.is_empty());
    }

    #[test]
    fn declarations() {
        let u = parse_ok(
            r#"
            @Deprecated package a.b;
            import java.util.*;
            import static java.lang.Math.max;
            /** @deprecated */
            public sealed interface Shape<T extends Comparable<? super T> & java.io.Serializable> permits Circle, Square {
                int X = 1 << 2 + 3, Y[] = {1, 2};
                default <U> java.util.Map.Entry<U, T>[] m(final @A int @B ... xs) throws Exception { return null; }
            }
            record Circle(int r, String... names) implements Shape<Integer> {
                Circle { if (r < 0) throw new IllegalArgumentException("}"); }
                static String s = """
                    text } block
                    """;
            }
            enum E { A(1) { void f() {} }, @Deprecated B; E(int x) {} E() {} }
            @interface Anno { int[] value() default {1, 2}; Class<?> k() default int[].class; E e() default E.A; }
            non-sealed class Square implements Shape<Integer> { class Inner {} static { int x = 1; } }
            "#,
        );
        assert_eq!(u.types.len(), 5);
        let shape = &u.types[0];
        assert!(shape.modifiers.deprecated_doc);
        assert!(shape.modifiers.has(modifier::SEALED));
        assert_eq!(shape.permits.as_ref().unwrap().len(), 2);
        assert_eq!(shape.type_parameters[0].bounds.len(), 2);
        let fields: Vec<_> = shape
            .members
            .iter()
            .filter(|m| matches!(m, Member::Field(_)))
            .collect();
        assert_eq!(fields.len(), 2);
        let Member::Method(m) = &shape.members[2] else {
            panic!()
        };
        assert!(m.modifiers.has(modifier::DEFAULT));
        assert!(m.parameters[0].is_varargs);
        let circle = &u.types[1];
        assert_eq!(circle.kind, TypeDeclKind::Record);
        assert_eq!(circle.record_components.len(), 2);
        assert!(matches!(&circle.members[0], Member::Method(m) if m.is_compact_constructor));
        let e = &u.types[2];
        assert_eq!(
            e.members
                .iter()
                .filter(|m| matches!(m, Member::EnumConstant(_)))
                .count(),
            2
        );
        let anno = &u.types[3];
        assert_eq!(anno.kind, TypeDeclKind::Annotation);
        assert!(anno
            .members
            .iter()
            .all(|m| matches!(m, Member::Method(m) if m.default_value.is_some())));
        assert!(u.types[4].modifiers.has(modifier::NON_SEALED));
    }

    #[test]
    fn expressions() {
        let u = parse_ok(
            "class A { int a = (int) 1L + (short) -2; Object o = (Runnable) () -> {}; boolean b = x instanceof String s && y > z >> 1; \
             int c = a < b ? 1 : 2; String s = A.class.getName() + new int[]{1}.length; Object l = x -> x + 1; Comparable<String> q = String::compareTo; \
             int[][] arr = {{1}, {}}; int sw = switch (a) { case 1 -> 2; default -> { yield 3; } }; Object g = Foo.<T>bar(); }",
        );
        assert_eq!(u.types[0].members.len(), 10);
        let Member::Field(f) = &u.types[0].members[0] else {
            panic!()
        };
        assert!(matches!(f.initializer, Some(Expr::Binary { .. })));
    }

    #[test]
    fn recovers_from_errors() {
        for src in [
            "class A { int x = ; void f() { } }",
            "class A { void f( { } int y; }",
            "class A { @ }",
            "class { }",
            "class A extends { }",
            "class A { int[] x = {1, 2; }",
            "}}}} class A {}",
            "class A { ) ( ] [ }",
            "enum E { A, B C; }",
            "import ;",
            "class A { int a = ((((((1)))))); }",
        ] {
            let _ = parse_compilation_unit(src);
        }
        let deep = format!(
            "class A {{ int a = {}1{}; }}",
            "(".repeat(5000),
            ")".repeat(5000)
        );
        let u = parse_compilation_unit(&deep);
        assert!(!u.errors.is_empty());
    }
}
