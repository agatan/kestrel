//! A small KDoc model: what the comment rules use from Kotlin's KDoc PSI.
//!
//! In our CST a KDoc is a single DOC_COMMENT token, so its inner structure is rebuilt here by
//! porting the Kotlin KDoc lexer and parser (Copyright JetBrains s.r.o. and Kotlin Programming
//! Language contributors, Apache License 2.0; modified: translated to Rust):
//! - compiler/psi/parser/src/org/jetbrains/kotlin/kdoc/lexer/KDoc.flex (`_KDocLexer`) and
//!   KDocLexer.java (token merging),
//! - compiler/psi/parser/src/org/jetbrains/kotlin/kdoc/parser/KDocParser.java (sections and tags,
//!   with PsiBuilder's default whitespace binding: elements never start or end with whitespace),
//! - compiler/psi/psi-api/src/org/jetbrains/kotlin/kdoc/psi/impl/{KDocTag,KDocSection}.kt and
//!   parser/KDocKnownTag.kt (`getName`, `getSubjectName`, `getContent`, `knownTag`),
//! - compiler/psi/psi-api/src/org/jetbrains/kotlin/psi/FindDocComment.kt (`KtDeclaration.docComment`).
//!
//! Known approximations: identifier letters use `char::is_alphabetic` / `_` / `$` instead of
//! Java's `isJavaIdentifierStart`, and offsets are byte based (Java counts UTF-16 units, which
//! only matters for the "4 spaces" indentation check on non-ASCII whitespace).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::is_declaration;

/// `KtDeclaration.docComment` (Kotlin's `findDocComment`): the first KDoc among the declaration's
/// children, looking into the modifier list too (a KDoc written after annotations).
pub fn doc_comment(t: &SyntaxTree, decl: NodeId) -> Option<NodeId> {
    for c in t.children(decl) {
        match t.kind(c) {
            DOC_COMMENT => return Some(c),
            MODIFIER_LIST => {
                if let Some(d) = t.first_child_of_kind(c, DOC_COMMENT) {
                    return Some(d);
                }
            }
            _ => {}
        }
    }
    None
}

/// The declaration whose `docComment` is `doc` (a DOC_COMMENT token), if any.
pub fn owner(t: &SyntaxTree, doc: NodeId) -> Option<NodeId> {
    let mut p = t.parent(doc)?;
    if t.kind(p) == MODIFIER_LIST {
        p = t.parent(p)?;
    }
    (is_declaration(t.kind(p)) && doc_comment(t, p) == Some(doc)).then_some(p)
}

/// `KDocKnownTag`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownTag {
    Author,
    Throws,
    Exception,
    Param,
    Receiver,
    Return,
    See,
    Since,
    Constructor,
    Property,
    Sample,
    Suppress,
}

impl KnownTag {
    /// `KDocKnownTag.findByTagName` (optional leading `@`, ASCII case-insensitive).
    pub fn find(name: &str) -> Option<KnownTag> {
        let name = name.strip_prefix('@').unwrap_or(name);
        const ALL: [(&str, KnownTag); 12] = [
            ("AUTHOR", KnownTag::Author),
            ("THROWS", KnownTag::Throws),
            ("EXCEPTION", KnownTag::Exception),
            ("PARAM", KnownTag::Param),
            ("RECEIVER", KnownTag::Receiver),
            ("RETURN", KnownTag::Return),
            ("SEE", KnownTag::See),
            ("SINCE", KnownTag::Since),
            ("CONSTRUCTOR", KnownTag::Constructor),
            ("PROPERTY", KnownTag::Property),
            ("SAMPLE", KnownTag::Sample),
            ("SUPPRESS", KnownTag::Suppress),
        ];
        ALL.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, t)| *t)
    }
    fn is_reference_required(self) -> bool {
        matches!(self, KnownTag::Throws | KnownTag::Exception | KnownTag::Param | KnownTag::See | KnownTag::Property | KnownTag::Sample)
    }
    fn is_section_start(self) -> bool {
        matches!(self, KnownTag::Constructor | KnownTag::Property)
    }
}

/// KDoc token types (`KDocTokens` plus `TokenType.WHITE_SPACE` / `BAD_CHARACTER`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tok {
    Start,
    End,
    LeadingAsterisk,
    Text,
    CodeBlockText,
    CodeSpanText,
    TagName,
    MarkdownLink,
    EscapedChar,
    LPar,
    RPar,
    WhiteSpace,
    BadCharacter,
}

impl Tok {
    /// `KDocTokens.CONTENT_TOKENS`.
    fn is_content(self) -> bool {
        matches!(
            self,
            Tok::Text | Tok::CodeBlockText | Tok::CodeSpanText | Tok::TagName | Tok::MarkdownLink | Tok::EscapedChar | Tok::LPar | Tok::RPar
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Tok,
    start: u32,
    end: u32,
}

/// A `KDOC_TAG` element: tokens `[first, last)`.
#[derive(Clone, Copy, Debug)]
struct TagRange {
    first: usize,
    last: usize,
}

/// A `KDOC_SECTION` element: tokens `[first, last)`, containing `tags`.
#[derive(Clone, Debug)]
struct SectionRange {
    first: usize,
    last: usize,
    /// Offset of an empty section (no tokens).
    empty_at: u32,
    tags: Vec<TagRange>,
}

/// A parsed KDoc (`KDocImpl`).
pub struct KDoc<'a> {
    text: &'a str,
    /// Absolute offset of the KDoc in the file.
    base: u32,
    tokens: Vec<Token>,
    sections: Vec<SectionRange>,
}

/// A `KDocSection`.
#[derive(Clone, Copy)]
pub struct Section<'d, 'a> {
    doc: &'d KDoc<'a>,
    s: &'d SectionRange,
}

/// A `KDocTag` (not a section).
#[derive(Clone, Copy)]
pub struct Tag<'d, 'a> {
    doc: &'d KDoc<'a>,
    r: TagRange,
}

enum Child {
    Token(usize),
    /// A nested tag (its tokens are skipped).
    Tag,
}

impl<'a> KDoc<'a> {
    /// Parse the DOC_COMMENT token `doc`.
    pub fn of(t: &'a SyntaxTree, doc: NodeId) -> KDoc<'a> {
        KDoc::parse(t.node_text(doc), t.node(doc).start)
    }

    pub fn parse(text: &'a str, base: u32) -> KDoc<'a> {
        let tokens = merge(text, Lexer::new(text).run());
        let sections = parse_sections(text, &tokens);
        KDoc { text, base, tokens, sections }
    }

    /// `getAllSections()`.
    pub fn sections(&self) -> impl Iterator<Item = Section<'_, 'a>> {
        self.sections.iter().map(move |s| Section { doc: self, s })
    }

    /// `getDefaultSection()`.
    pub fn default_section(&self) -> Section<'_, 'a> {
        Section { doc: self, s: &self.sections[0] }
    }

    fn tok_text(&self, i: usize) -> &'a str {
        let tk = self.tokens[i];
        &self.text[tk.start as usize..tk.end as usize]
    }

    fn kind(&self, i: usize) -> Tok {
        self.tokens[i].kind
    }

    fn range_of(&self, first: usize, last: usize, empty_at: u32) -> (u32, u32) {
        if first >= last {
            return (self.base + empty_at, self.base + empty_at);
        }
        (self.base + self.tokens[first].start, self.base + self.tokens[last - 1].end)
    }

    /// `KDocTag.getName()` for a tag starting at token `first`.
    fn tag_name(&self, first: usize) -> Option<&'a str> {
        (self.kind(first) == Tok::TagName).then(|| &self.tok_text(first)[1..])
    }

    /// `childrenAfterTagName()` of the children `[first, last)` (tags inside are single children).
    fn children(&self, first: usize, last: usize, tags: &[TagRange]) -> Vec<Child> {
        let mut out = Vec::new();
        let mut i = first;
        let mut tags = tags.iter().peekable();
        while i < last {
            if let Some(tag) = tags.next_if(|t| t.first == i) {
                out.push(Child::Tag);
                i = tag.last;
            } else {
                out.push(Child::Token(i));
                i += 1;
            }
        }
        let is_tok = |c: &Child, k: Tok| matches!(c, Child::Token(i) if self.kind(*i) == k);
        let skip_name = out.iter().take_while(|c| is_tok(c, Tok::TagName)).count();
        let skip_ws = out[skip_name..].iter().take_while(|c| is_tok(c, Tok::WhiteSpace)).count();
        out.drain(..skip_name + skip_ws);
        out
    }

    /// `KDocTag.getContent()` of an element with the given children and name.
    fn content(&self, mut children: Vec<Child>, name: Option<&str>) -> String {
        if has_subject(self, &children, name) {
            children.remove(0);
        }
        let mut builder = String::new();
        let mut code_block = String::new();
        let mut in_code_block = false;
        let mut content_started = false;
        let mut after_asterisk = false;
        let mut indented_code_block = false;

        let flush = |builder: &mut String, code_block: &mut String, in_code_block: &mut bool, indented: bool| {
            if *in_code_block {
                builder.push_str(&trim_common_indent(code_block, indented));
                code_block.clear();
                *in_code_block = false;
            }
        };

        for child in children {
            let i = match child {
                Child::Tag => break,
                Child::Token(i) => i,
            };
            let kind = self.kind(i);
            let text = self.tok_text(i);
            let is_text_indented = text.starts_with("    ") || text.starts_with('\t');
            if kind == Tok::CodeBlockText {
                indented_code_block = (!in_code_block || indented_code_block) && is_text_indented;
                in_code_block = true;
            } else if kind.is_content() {
                flush(&mut builder, &mut code_block, &mut in_code_block, indented_code_block);
                indented_code_block = false;
            }
            let target = if in_code_block { &mut code_block } else { &mut builder };
            if kind.is_content() {
                let trim_leading = (!content_started || after_asterisk) && !(in_code_block || is_text_indented);
                target.push_str(if trim_leading { text.trim_start_matches(kt_is_whitespace) } else { text });
                content_started = true;
                after_asterisk = false;
            }
            if kind == Tok::LeadingAsterisk {
                after_asterisk = true;
            }
            if kind == Tok::WhiteSpace && content_started {
                for _ in 0..text.matches('\n').count() {
                    target.push('\n');
                }
            }
        }
        flush(&mut builder, &mut code_block, &mut in_code_block, indented_code_block);
        builder.trim_end_matches([' ', '\t']).to_owned()
    }

    /// `getSubjectName()` of an element with the given children and name.
    fn subject_name(&self, children: &[Child], name: Option<&str>) -> Option<&'a str> {
        if !has_subject(self, children, name) {
            return None;
        }
        let Child::Token(i) = children[0] else { return None };
        let text = self.tok_text(i);
        // `KDocLink.getLinkText()`: strips enclosing brackets.
        Some(if text.len() >= 2 && text.starts_with('[') && text.ends_with(']') { &text[1..text.len() - 1] } else { text })
    }
}

/// `KDocTag.hasSubject`: a reference-requiring known tag whose first child after the name is a link.
fn has_subject(doc: &KDoc<'_>, children: &[Child], name: Option<&str>) -> bool {
    name.and_then(KnownTag::find).is_some_and(KnownTag::is_reference_required)
        && matches!(children.first(), Some(Child::Token(i)) if doc.kind(*i) == Tok::MarkdownLink)
}

impl<'d, 'a> Section<'d, 'a> {
    /// The tag that is the section's first child (sections started by a tag), if any.
    fn first_tag(&self) -> Option<Tag<'d, 'a>> {
        self.s.tags.first().filter(|t| t.first == self.s.first).map(|r| Tag { doc: self.doc, r: *r })
    }

    /// `KDocSection.getName()`: the name of the tag starting the section.
    #[cfg(test)]
    pub fn name(&self) -> Option<&'a str> {
        self.first_tag().and_then(|t| t.name())
    }

    /// Absolute text range.
    pub fn range(&self) -> (u32, u32) {
        self.doc.range_of(self.s.first, self.s.last, self.s.empty_at)
    }

    /// `KDocSection.getContent()`.
    pub fn content(&self) -> String {
        match self.first_tag() {
            Some(t) => t.content(),
            None => self.doc.content(self.doc.children(self.s.first, self.s.last, &self.s.tags), None),
        }
    }

    /// The `KDocTag` children of the section (`getChildrenOfType<KDocTag>()`).
    pub fn tags(&self) -> impl Iterator<Item = Tag<'d, 'a>> + '_ {
        let doc = self.doc;
        self.s.tags.iter().map(move |r| Tag { doc, r: *r })
    }

    /// `findTagsByName(name)`.
    pub fn find_tags_by_name<'s>(&'s self, name: &'s str) -> impl Iterator<Item = Tag<'d, 'a>> + 's {
        self.tags().filter(move |t| t.name() == Some(name))
    }
}

impl<'d, 'a> Tag<'d, 'a> {
    /// `KDocTag.getName()` (without `@`).
    pub fn name(&self) -> Option<&'a str> {
        self.doc.tag_name(self.r.first)
    }

    /// `KDocTag.knownTag`.
    pub fn known_tag(&self) -> Option<KnownTag> {
        self.name().and_then(KnownTag::find)
    }

    /// `KDocTag.getSubjectName()`.
    pub fn subject_name(&self) -> Option<&'a str> {
        self.doc.subject_name(&self.doc.children(self.r.first, self.r.last, &[]), self.name())
    }

    /// `KDocTag.getContent()`.
    pub fn content(&self) -> String {
        self.doc.content(self.doc.children(self.r.first, self.r.last, &[]), self.name())
    }

    /// The tag's text (`KDocTag.text`).
    pub fn text(&self) -> &'a str {
        let (s, e) = self.range();
        &self.doc.text[(s - self.doc.base) as usize..(e - self.doc.base) as usize]
    }

    /// Absolute text range.
    pub fn range(&self) -> (u32, u32) {
        self.doc.range_of(self.r.first, self.r.last, 0)
    }
}

// ------------------------------------------------------------------------------------ parser

/// `KDocParser`, with PsiBuilder's default edge binding (elements exclude leading and trailing
/// whitespace tokens; lookahead skips whitespace).
fn parse_sections(text: &str, toks: &[Token]) -> Vec<SectionRange> {
    let n = toks.len();
    let next_non_ws = |mut i: usize| {
        while i < n && toks[i].kind == Tok::WhiteSpace {
            i += 1;
        }
        i
    };
    // End of an element done before token `i`: trailing whitespace is left outside.
    let trim_back = |first: usize, mut i: usize| {
        while i > first && toks[i - 1].kind == Tok::WhiteSpace {
            i -= 1;
        }
        i
    };
    let kind_at = |i: usize| if i < n { Some(toks[i].kind) } else { None };
    let at_end_of_tag = |i: usize| match kind_at(i) {
        Some(Tok::End) => true,
        Some(Tok::LeadingAsterisk) => {
            let mut j = next_non_ws(i + 1);
            if kind_at(j) == Some(Tok::Text) {
                j = next_non_ws(j + 1);
            }
            kind_at(j) == Some(Tok::TagName)
        }
        _ => false,
    };
    let offset_at = |i: usize| if i < n { toks[i].start } else { text.len() as u32 };
    let new_section = |first: usize| SectionRange { first, last: first, empty_at: offset_at(first), tags: Vec::new() };
    let close = |mut s: SectionRange, at: usize, out: &mut Vec<SectionRange>| {
        s.last = trim_back(s.first, at).max(s.first);
        out.push(s);
    };

    let mut sections = Vec::new();
    let mut i = 0;
    if kind_at(0) == Some(Tok::Start) {
        i = 1;
    }
    let mut current = Some(new_section(next_non_ws(i)));
    loop {
        i = next_non_ws(i);
        let Some(kind) = kind_at(i) else { break };
        match kind {
            Tok::TagName => {
                let name = &text[toks[i].start as usize..toks[i].end as usize];
                if KnownTag::find(name).is_some_and(KnownTag::is_section_start) {
                    if let Some(s) = current.take() {
                        close(s, i, &mut sections);
                    }
                    current = Some(new_section(i));
                }
                let first = i;
                i += 1;
                loop {
                    i = next_non_ws(i);
                    if i >= n || at_end_of_tag(i) {
                        break;
                    }
                    i += 1;
                }
                let tag = TagRange { first, last: trim_back(first, i) };
                if let Some(s) = current.as_mut() {
                    s.tags.push(tag);
                }
            }
            Tok::End => {
                if let Some(s) = current.take() {
                    close(s, i, &mut sections);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if let Some(s) = current.take() {
        close(s, n, &mut sections);
    }
    sections
}

// ------------------------------------------------------------------------------------ lexer

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Initial,
    LineBeginning,
    ContentsBeginning,
    TagBeginning,
    TagTextBeginning,
    Contents,
    CodeBlock,
    CodeBlockLineBeginning,
    CodeBlockContentsBeginning,
    IndentedCodeBlock,
    CodeSpanContents,
    CodeSpanLineBeginning,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockType {
    Paragraph,
    Code,
}

/// Port of the JFlex lexer `_KDocLexer` (longest match, ties resolved by rule order).
struct Lexer<'a> {
    s: &'a str,
    b: &'a [u8],
    state: State,
    consecutive_line_break_count: u32,
    code_fence_char: u8,
    code_fence_length: usize,
    last_block_type: Option<BlockType>,
}

fn is_ws_char(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\x0c')
}

fn is_line_break(c: u8) -> bool {
    matches!(c, b'\r' | b'\n')
}

/// Java `Character.isJavaIdentifierStart` (approximation, see module docs).
fn is_jletter(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphabetic()
}

/// Java `Character.isWhitespace`.
fn java_is_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '\x1c'..='\x1f')
        || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

/// Kotlin `Char.isWhitespace()` (Java `isWhitespace || isSpaceChar`).
pub fn kt_is_whitespace(c: char) -> bool {
    java_is_whitespace(c) || (c.is_whitespace() && c != '\u{85}')
}

impl<'a> Lexer<'a> {
    fn new(s: &'a str) -> Lexer<'a> {
        Lexer {
            s,
            b: s.as_bytes(),
            state: State::Initial,
            consecutive_line_break_count: 0,
            code_fence_char: 0,
            code_fence_length: 0,
            last_block_type: None,
        }
    }

    fn begin_and_update(&mut self, state: State) {
        self.consecutive_line_break_count =
            if matches!(state, State::LineBeginning | State::CodeBlockLineBeginning) { self.consecutive_line_break_count + 1 } else { 0 };
        self.state = state;
    }

    fn run(mut self) -> Vec<Token> {
        let mut out = Vec::new();
        let mut p = 0;
        while p < self.b.len() {
            let (kind, len) = self.next_token(p);
            debug_assert!(len > 0);
            out.push(Token { kind, start: p as u32, end: (p + len) as u32 });
            p += len;
        }
        out
    }

    fn char_len(&self, p: usize) -> usize {
        self.s[p..].chars().next().map_or(1, char::len_utf8)
    }

    fn run_of(&self, p: usize, c: u8) -> usize {
        self.b[p..].iter().take_while(|&&x| x == c).count()
    }

    fn ws_len(&self, p: usize) -> usize {
        self.b[p..].iter().take_while(|&&x| is_ws_char(x)).count()
    }

    /// `KDOC_END = "*"+ "/"`.
    fn kdoc_end_len(&self, p: usize) -> Option<usize> {
        let stars = self.run_of(p, b'*');
        (stars > 0 && self.b.get(p + stars) == Some(&b'/')).then_some(stars + 1)
    }

    fn plain_identifier_len(&self, p: usize) -> usize {
        let mut chars = self.s[p..].char_indices();
        match chars.next() {
            Some((_, c)) if is_jletter(c) => {}
            _ => return 0,
        }
        for (i, c) in chars {
            if !(is_jletter(c) || c.is_ascii_digit()) {
                return i;
            }
        }
        self.s.len() - p
    }

    /// `IDENTIFIER = PLAIN_IDENTIFIER | `[^`\n]+``.
    fn identifier_len(&self, p: usize) -> usize {
        if self.b.get(p) == Some(&b'`') {
            let body = self.b[p + 1..].iter().take_while(|&&x| x != b'`' && x != b'\n').count();
            return if body > 0 && self.b.get(p + 1 + body) == Some(&b'`') { body + 2 } else { 0 };
        }
        self.plain_identifier_len(p)
    }

    /// `QUALIFIED_NAME = IDENTIFIER ([\.] IDENTIFIER?)*`.
    fn qualified_name_len(&self, p: usize) -> usize {
        let mut len = self.identifier_len(p);
        if len == 0 {
            return 0;
        }
        while self.b.get(p + len) == Some(&b'.') {
            len += 1;
            len += self.identifier_len(p + len);
        }
        len
    }

    /// `CODE_LINK = \[ QUALIFIED_NAME \]`.
    fn code_link_len(&self, p: usize) -> usize {
        if self.b.get(p) != Some(&b'[') {
            return 0;
        }
        let qn = self.qualified_name_len(p + 1);
        if qn > 0 && self.b.get(p + 1 + qn) == Some(&b']') {
            qn + 2
        } else {
            0
        }
    }

    /// `CODE_FENCE_START / {LINE_BREAK_CHAR}`.
    fn code_fence_start_len(&self, p: usize) -> usize {
        let c = self.b[p];
        let run = self.run_of(p, c);
        if !matches!(c, b'`' | b'~') || run < 3 {
            return 0;
        }
        let rest = self.b[p + run..].iter().take_while(|&&x| !is_line_break(x) && !(c == b'`' && x == b'`')).count();
        if self.b.get(p + run + rest).is_some_and(|&x| is_line_break(x)) {
            run + rest
        } else {
            0
        }
    }

    /// `CODE_FENCE_END / [ \t\f]* [\n]`.
    fn code_fence_end_len(&self, p: usize) -> usize {
        let c = self.b[p];
        if !matches!(c, b'`' | b'~') {
            return 0;
        }
        let run = self.run_of(p, c);
        let ws = self.ws_len(p + run);
        if self.b.get(p + run + ws) == Some(&b'\n') {
            run
        } else {
            0
        }
    }

    /// `ESCAPED_CHARS`.
    fn is_escaped(&self, p: usize) -> bool {
        self.b[p] == b'\\' && self.b.get(p + 1).is_some_and(|c| br##"!#$%&'()*+,-./:;<=>?@_`{|}~"^[\]"##.contains(c))
    }

    fn has_matching_close_fence(&self, from: usize, c: u8, length: usize) -> bool {
        #[derive(PartialEq)]
        enum LinePos {
            AfterNewline,
            AfterLeadingAsterisk,
            InContent,
        }
        let b = self.b;
        let mut pos = from;
        let mut line_pos = LinePos::InContent;
        while pos < b.len() {
            let ch = b[pos];
            if ch == b'\n' {
                if line_pos != LinePos::InContent {
                    return false;
                }
                line_pos = LinePos::AfterNewline;
                pos += 1;
            } else if self.s[pos..].starts_with(java_is_whitespace) {
                pos += self.char_len(pos);
            } else if line_pos == LinePos::AfterNewline && ch == b'*' {
                pos += self.run_of(pos, b'*');
                if b.get(pos) == Some(&b'/') {
                    return false;
                }
                line_pos = LinePos::AfterLeadingAsterisk;
            } else if ch == c {
                let run = self.run_of(pos, c);
                pos += run;
                if run == length {
                    return true;
                }
                line_pos = LinePos::InContent;
            } else {
                line_pos = LinePos::InContent;
                pos += self.char_len(pos);
            }
        }
        false
    }

    fn is_last(&self, p: usize, len: usize) -> bool {
        p + len == self.b.len()
    }

    /// `{BACKTICK_STRING}` in CONTENTS(_BEGINNING) / TAG_TEXT_BEGINNING: maybe starts a code span.
    fn backtick_string(&mut self, p: usize) -> (Tok, usize) {
        let len = self.run_of(p, b'`');
        self.code_fence_char = b'`';
        self.code_fence_length = len;
        if self.has_matching_close_fence(p + len, b'`', len) {
            self.begin_and_update(State::CodeSpanContents);
        }
        (Tok::Text, len)
    }

    /// Rules shared by LINE_BEGINNING, CONTENTS_BEGINNING and CONTENTS.
    fn contents_common(&mut self, p: usize) -> (Tok, usize) {
        let c = self.b[p];
        if is_line_break(c) {
            self.begin_and_update(State::LineBeginning);
            return (Tok::WhiteSpace, 1);
        }
        let ws = self.ws_len(p);
        if ws > 0 {
            // LINE_BEGINNING whitespace is matched by an earlier rule.
            let state = self.state;
            let tab_or_long = ws >= 4 || c == b'\t' || self.b[p + ws - 1] == b'\t';
            if state == State::ContentsBeginning
                && tab_or_long
                && (self.last_block_type != Some(BlockType::Paragraph) || self.consecutive_line_break_count >= 2)
            {
                self.state = State::IndentedCodeBlock;
                self.last_block_type = Some(BlockType::Code);
                return (Tok::CodeBlockText, ws);
            }
            self.state = if state == State::ContentsBeginning { State::ContentsBeginning } else { State::Contents };
            return (Tok::Text, ws);
        }
        self.last_block_type = Some(BlockType::Paragraph);
        if self.is_escaped(p) {
            self.begin_and_update(State::Contents);
            return (Tok::EscapedChar, 2);
        }
        if c == b'(' || c == b')' {
            self.begin_and_update(State::Contents);
            return (if c == b'(' { Tok::LPar } else { Tok::RPar }, 1);
        }
        let link = self.code_link_len(p);
        if link > 0 && self.b.get(p + link).is_some_and(|&n| n != b'(' && n != b'[') {
            self.begin_and_update(State::Contents);
            return (Tok::MarkdownLink, link);
        }
        self.begin_and_update(State::Contents);
        (Tok::Text, self.char_len(p))
    }

    fn next_token(&mut self, p: usize) -> (Tok, usize) {
        let c = self.b[p];
        let end = self.kdoc_end_len(p);
        match self.state {
            State::Initial => {
                if self.s[p..].starts_with("/**") {
                    self.begin_and_update(State::ContentsBeginning);
                    return (Tok::Start, 3);
                }
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::Text }, len);
                }
                self.last_block_type = Some(BlockType::Paragraph);
                (Tok::BadCharacter, self.char_len(p))
            }
            State::CodeSpanContents => {
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::CodeSpanText }, len);
                }
                if is_line_break(c) {
                    self.begin_and_update(State::CodeSpanLineBeginning);
                    return (Tok::WhiteSpace, 1);
                }
                if c == b'`' {
                    let len = self.run_of(p, c);
                    if len == self.code_fence_length && c == self.code_fence_char {
                        self.code_fence_length = 0;
                        self.code_fence_char = 0;
                        self.begin_and_update(State::Contents);
                        return (Tok::Text, len);
                    }
                    return (Tok::CodeSpanText, len);
                }
                (Tok::CodeSpanText, self.char_len(p))
            }
            State::CodeSpanLineBeginning => {
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::Text }, len);
                }
                let ws = self.ws_len(p);
                if ws > 0 {
                    return (Tok::WhiteSpace, ws);
                }
                if c == b'*' {
                    self.begin_and_update(State::CodeSpanContents);
                    return (Tok::LeadingAsterisk, self.run_of(p, b'*'));
                }
                self.last_block_type = Some(BlockType::Paragraph);
                (Tok::BadCharacter, self.char_len(p))
            }
            State::IndentedCodeBlock | State::CodeBlock | State::CodeBlockContentsBeginning | State::CodeBlockLineBeginning => {
                let line_beginning = self.state == State::CodeBlockLineBeginning;
                if let Some(len) = end {
                    let text = if line_beginning { Tok::Text } else { Tok::CodeBlockText };
                    return (if self.is_last(p, len) { Tok::End } else { text }, len);
                }
                let ws = self.ws_len(p);
                if line_beginning && ws > 0 {
                    return (Tok::WhiteSpace, ws);
                }
                if line_beginning && c == b'*' {
                    self.state = State::CodeBlockContentsBeginning;
                    return (Tok::LeadingAsterisk, self.run_of(p, b'*'));
                }
                if matches!(self.state, State::CodeBlockLineBeginning | State::CodeBlockContentsBeginning) {
                    let len = self.code_fence_end_len(p);
                    if len > 0 {
                        if len == self.code_fence_length && c == self.code_fence_char {
                            self.code_fence_char = 0;
                            self.code_fence_length = 0;
                            self.begin_and_update(State::Contents);
                            return (Tok::Text, len);
                        }
                        return (Tok::CodeBlockText, len);
                    }
                }
                let indented = self.state == State::IndentedCodeBlock;
                if is_line_break(c) {
                    self.begin_and_update(if indented { State::LineBeginning } else { State::CodeBlockLineBeginning });
                    return (Tok::WhiteSpace, 1);
                }
                if ws > 0 {
                    return (Tok::CodeBlockText, ws);
                }
                self.begin_and_update(if indented { State::IndentedCodeBlock } else { State::CodeBlock });
                (Tok::CodeBlockText, self.char_len(p))
            }
            State::LineBeginning => {
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::Text }, len);
                }
                let ws = self.ws_len(p);
                if ws > 0 {
                    return (Tok::WhiteSpace, ws);
                }
                if c == b'*' {
                    self.state = State::ContentsBeginning;
                    return (Tok::LeadingAsterisk, self.run_of(p, b'*'));
                }
                self.contents_common(p)
            }
            State::ContentsBeginning | State::Contents => {
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::Text }, len);
                }
                if self.state == State::ContentsBeginning {
                    if c == b'@' {
                        let ident = self.plain_identifier_len(p + 1);
                        if ident > 0 {
                            self.last_block_type = Some(BlockType::Paragraph);
                            let name = &self.s[p..p + 1 + ident];
                            let reference = KnownTag::find(name).is_some_and(KnownTag::is_reference_required);
                            self.begin_and_update(if reference { State::TagBeginning } else { State::TagTextBeginning });
                            return (Tok::TagName, 1 + ident);
                        }
                    }
                    let fence = self.code_fence_start_len(p);
                    if fence > 0 {
                        self.last_block_type = Some(BlockType::Code);
                        self.code_fence_char = c;
                        self.code_fence_length = self.run_of(p, c);
                        self.begin_and_update(State::CodeBlockLineBeginning);
                        return (Tok::Text, fence);
                    }
                }
                if c == b'`' {
                    return self.backtick_string(p);
                }
                self.contents_common(p)
            }
            State::TagBeginning => {
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::Text }, len);
                }
                if is_line_break(c) {
                    self.begin_and_update(State::LineBeginning);
                    return (Tok::WhiteSpace, 1);
                }
                let ws = self.ws_len(p);
                if ws > 0 {
                    return (Tok::WhiteSpace, ws);
                }
                let link = self.code_link_len(p).max(self.qualified_name_len(p));
                if link > 0 {
                    self.begin_and_update(State::TagTextBeginning);
                    return (Tok::MarkdownLink, link);
                }
                self.begin_and_update(State::Contents);
                (Tok::Text, self.char_len(p))
            }
            State::TagTextBeginning => {
                if let Some(len) = end {
                    return (if self.is_last(p, len) { Tok::End } else { Tok::Text }, len);
                }
                if is_line_break(c) {
                    self.begin_and_update(State::LineBeginning);
                    return (Tok::WhiteSpace, 1);
                }
                let ws = self.ws_len(p);
                if ws > 0 {
                    return (Tok::WhiteSpace, ws);
                }
                let link = self.code_link_len(p);
                if link > 0 {
                    self.begin_and_update(State::Contents);
                    return (Tok::MarkdownLink, link);
                }
                if c == b'`' {
                    return self.backtick_string(p);
                }
                self.begin_and_update(State::Contents);
                (Tok::Text, self.char_len(p))
            }
        }
    }
}

/// `KDocLexer`'s merge function: consecutive TEXT / CODE_BLOCK_TEXT / CODE_SPAN_TEXT /
/// WHITE_SPACE tokens are merged; a code block token followed by a closing fence becomes TEXT.
fn merge(text: &str, raw: Vec<Token>) -> Vec<Token> {
    let is_valid_code_fence = |t: &Token| {
        let s = &text.as_bytes()[t.start as usize..t.end as usize];
        s.len() >= 3 && matches!(s[0], b'`' | b'~') && s.iter().all(|&c| c == s[0])
    };
    let mut out = Vec::with_capacity(raw.len());
    let mut k = 0;
    while k < raw.len() {
        let mut t = raw[k];
        k += 1;
        if t.kind == Tok::CodeBlockText && k < raw.len() && raw[k].kind == Tok::Text && is_valid_code_fence(&raw[k]) {
            t.end = raw[k].end;
            t.kind = Tok::Text;
            k += 1;
        } else if matches!(t.kind, Tok::CodeBlockText | Tok::CodeSpanText | Tok::Text | Tok::WhiteSpace) {
            while k < raw.len() && raw[k].kind == t.kind {
                t.end = raw[k].end;
                k += 1;
            }
        }
        out.push(t);
    }
    out
}

/// `KDocTag.trimCommonIndent`.
fn trim_common_indent(block: &str, prepend_4_spaces: bool) -> String {
    let lines = kt_lines(block);
    let is_blank = |l: &str| l.chars().all(kt_is_whitespace);
    let min_indent = lines
        .iter()
        .filter(|l| !is_blank(l))
        // `indexOfFirst { !it.isWhitespace() }` counts UTF-16 chars; count chars here.
        .map(|l| l.chars().take_while(|c| kt_is_whitespace(*c)).count())
        .min()
        .unwrap_or(0);
    let processed: Vec<String> = lines
        .iter()
        .map(|l| {
            if is_blank(l) {
                String::new()
            } else {
                let dropped: String = l.chars().skip(min_indent).collect();
                if prepend_4_spaces { format!("    {dropped}") } else { dropped }
            }
        })
        .collect();
    processed.join("\n")
}

/// Kotlin `CharSequence.lines()`.
fn kt_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            b'\r' => {
                out.push(&s[start..i]);
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections(doc: &str) -> Vec<(Option<String>, String, Vec<(Option<String>, Option<String>)>)> {
        let k = KDoc::parse(doc, 0);
        k.sections()
            .map(|s| {
                let (a, b) = s.range();
                (
                    s.name().map(str::to_owned),
                    doc[a as usize..b as usize].to_owned(),
                    s.tags().map(|t| (t.name().map(str::to_owned), t.subject_name().map(str::to_owned))).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn sections_and_tags() {
        // Kotlin testData/psi/kdoc/Sections.kt
        let doc = "/**\n * This is the doc comment for a class.\n * @param T a type parameter.\n * @constructor This is the doc comment for the primary constructor.\n * @param a a constructor parameter.\n */";
        let s = sections(doc);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].0, None);
        assert_eq!(s[0].1, "* This is the doc comment for a class.\n * @param T a type parameter.\n * ");
        assert_eq!(s[0].2, vec![(Some("param".into()), Some("T".into()))]);
        assert_eq!(s[1].0.as_deref(), Some("constructor"));
        assert_eq!(s[1].2, vec![(Some("constructor".into()), None), (Some("param".into()), Some("a".into()))]);
        let k = KDoc::parse(doc, 0);
        assert_eq!(k.default_section().content(), "This is the doc comment for a class.\n");
    }

    #[test]
    fn subject_in_brackets_and_qualified() {
        let s = sections("/** @param [x] foo\n * @throws a.b.C when\n * @return [x] */");
        assert_eq!(
            s[0].2,
            vec![(Some("param".into()), Some("x".into())), (Some("throws".into()), Some("a.b.C".into())), (Some("return".into()), None)]
        );
    }

    #[test]
    fn default_section_content() {
        let k = KDoc::parse("/** Some doc */", 0);
        assert_eq!(k.default_section().content(), "Some doc");
        let k = KDoc::parse("/**\n */", 0);
        assert_eq!(k.default_section().content(), "");
    }
}
