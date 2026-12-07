package syntax

// Port of crates/kestrel_java/src/syntax/parser.rs: a declaration-level Java 21 parser written
// from the JLS (chapters 7-9, 15 for the expression subset). Bodies are skipped by balanced
// bracket scanning over tokens (the lexer has already consumed strings, character literals,
// text blocks and comments). Errors are recorded and parsing resumes at the next member; the
// parser never panics and always terminates (every loop consumes a token or exits).
//
// A false ok result is the Rust parser's Bail: give up on this construct, the error has been
// recorded.

import (
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

// maxDepth: expression nesting deeper than this is reported as an error instead of recursing.
const maxDepth = 200

// tokenBuffers recycles token buffers: the tree does not refer to tokens.
var tokenBuffers = sync.Pool{New: func() any { return new([]Token) }}

// ParseCompilationUnit parses a Java source text (unicode escapes already translated).
func ParseCompilationUnit(text string) *CompilationUnit {
	buf := tokenBuffers.Get().(*[]Token)
	lexed := LexAppend(*buf, text)
	p := &parser{text: text, tokens: lexed.Tokens}
	for _, e := range lexed.Errors {
		p.errors = append(p.errors, ParseError{e.Offset, e.Message})
	}
	u := p.compilationUnit()
	u.Errors = p.errors
	*buf = lexed.Tokens[:0]
	tokenBuffers.Put(buf)
	return u
}

type parser struct {
	text   string
	tokens []Token
	pos    int
	errors []ParseError
	depth  int
}

// primitiveKeyword: ok false when k is not a primitive type keyword (void is PVoid).
func primitiveKeyword(k Keyword) (PrimType, bool) {
	switch k {
	case KwBoolean:
		return PBoolean, true
	case KwChar:
		return PChar, true
	case KwByte:
		return PByte, true
	case KwShort:
		return PShort, true
	case KwInt:
		return PInt, true
	case KwFloat:
		return PFloat, true
	case KwLong:
		return PLong, true
	case KwDouble:
		return PDouble, true
	case KwVoid:
		return PVoid, true
	}
	return 0, false
}

func modifierKeyword(k Keyword) uint32 {
	switch k {
	case KwPublic:
		return ModPublic
	case KwProtected:
		return ModProtected
	case KwPrivate:
		return ModPrivate
	case KwStatic:
		return ModStatic
	case KwFinal:
		return ModFinal
	case KwAbstract:
		return ModAbstract
	case KwNative:
		return ModNative
	case KwSynchronized:
		return ModSynchronized
	case KwTransient:
		return ModTransient
	case KwVolatile:
		return ModVolatile
	case KwStrictfp:
		return ModStrictfp
	case KwDefault:
		return ModDefault
	}
	return 0
}

// ---------------------------------------------------------------------------- token cursor

func (p *parser) tok(n int) *Token { return &p.tokens[min(p.pos+n, len(p.tokens)-1)] }
func (p *parser) cur() *Token      { return p.tok(0) }
func (p *parser) kind(n int) TokenKind {
	return p.tok(n).Kind
}
func (p *parser) at(k TokenKind) bool   { return p.cur().Kind == k }
func (p *parser) atKw(k Keyword) bool   { return p.cur().Keyword == k }
func (p *parser) atEOF() bool           { return p.at(TEof) }
func (p *parser) text_(t *Token) string { return p.text[t.Start:t.End] }

func (p *parser) isIdentText(n int, text string) bool {
	t := p.tok(n)
	return t.Kind == TIdentifier && p.text_(t) == text
}

func (p *parser) bump() Token {
	t := *p.cur()
	if t.Kind != TEof {
		p.pos++
	}
	return t
}

func (p *parser) eat(k TokenKind) bool {
	if p.at(k) {
		p.bump()
		return true
	}
	return false
}

func (p *parser) eatKw(k Keyword) bool {
	if p.atKw(k) {
		p.bump()
		return true
	}
	return false
}

func (p *parser) errorHere(message string) {
	offset := p.cur().Start
	// One error per position is enough; recovery may revisit the same token.
	if n := len(p.errors); n > 0 && p.errors[n-1].Offset == offset {
		return
	}
	p.errors = append(p.errors, ParseError{offset, message})
}

func (p *parser) expect(k TokenKind, what string) (Token, bool) {
	if p.at(k) {
		return p.bump(), true
	}
	p.errorHere("expected " + what)
	return Token{}, false
}

// atIdent: identifiers, plus contextual keywords that lex as identifiers anyway, plus `_`.
func (p *parser) atIdent() bool { return p.at(TIdentifier) || p.atKw(KwUnderscore) }

func (p *parser) ident() (Ident, bool) {
	if p.atIdent() {
		t := p.bump()
		return Ident{sema.NewName(p.text_(&t)), Span{t.Start, t.End}}, true
	}
	p.errorHere("expected identifier")
	return Ident{}, false
}

func (p *parser) spanFrom(start uint32) Span {
	end := start
	if p.pos > 0 {
		end = p.tokens[p.pos-1].End
	}
	return Span{start, max(end, start)}
}

// matchingClose is the index of the token closing the bracket opened at pos+n, if balanced.
func (p *parser) matchingClose(n int) (int, bool) {
	var stack []TokenKind
	// open counts the openers of each kind on the stack, so a stray closer is checked in O(1).
	var open [3]int
	for i := p.pos + n; i < len(p.tokens); i++ {
		k := p.tokens[i].Kind
		switch k {
		case TLParen, TLBracket, TLBrace:
			stack = append(stack, k)
			open[bracketIndex(k)]++
		case TRParen, TRBracket, TRBrace:
			opener := TLBrace
			switch k {
			case TRParen:
				opener = TLParen
			case TRBracket:
				opener = TLBracket
			}
			// Tolerate stray closers of other kinds: unwind to the matching opener.
			if open[bracketIndex(opener)] > 0 {
				for len(stack) > 0 {
					top := stack[len(stack)-1]
					stack = stack[:len(stack)-1]
					open[bracketIndex(top)]--
					if top == opener {
						break
					}
				}
			} else if len(stack) == 0 {
				return 0, false
			}
			if len(stack) == 0 {
				return i, true
			}
		case TEof:
			return 0, false
		}
	}
	return 0, false
}

func bracketIndex(opener TokenKind) int {
	switch opener {
	case TLParen:
		return 0
	case TLBracket:
		return 1
	}
	return 2
}

// skipBalanced skips the bracketed group starting at the current token (an opener).
func (p *parser) skipBalanced() bool {
	if c, ok := p.matchingClose(0); ok {
		p.pos = c + 1
		return true
	}
	p.errorHere("unbalanced brackets")
	p.pos = len(p.tokens) - 1
	return false
}

// recoverMember is error recovery inside a class body: skip to just after the next `;` at
// bracket depth 0, or past a `{...}` group, or stop before a `}` that closes the body.
func (p *parser) recoverMember() {
	for {
		switch p.kind(0) {
		case TEof, TRBrace:
			return
		case TSemicolon:
			p.bump()
			return
		case TLBrace:
			p.skipBalanced()
			return
		case TLParen, TLBracket:
			if !p.skipBalanced() {
				return
			}
		default:
			p.bump()
		}
	}
}

// ---------------------------------------------------------------------------- compilation unit

func (p *parser) compilationUnit() *CompilationUnit {
	u := &CompilationUnit{}
	var pending *Modifiers
	// Package declaration (possibly annotated).
	mods := p.modifiers()
	if p.atKw(KwPackage) {
		p.bump()
		if name, ok := p.qualifiedName(); ok {
			u.Package = &PackageDecl{Annotations: mods.Annotations, Name: name}
		}
		if !p.eat(TSemicolon) {
			p.errorHere("expected ';'")
		}
	} else {
		pending = &mods
	}
	// Imports.
	if pending == nil || (pending.Flags == 0 && len(pending.Annotations) == 0) {
		pending = nil
		for p.atKw(KwImport) || p.at(TSemicolon) {
			if p.eat(TSemicolon) {
				continue
			}
			p.bump()
			if i, ok := p.importRest(); ok {
				u.Imports = append(u.Imports, i)
			} else {
				p.recoverMember()
			}
		}
	}
	// Type declarations (or a module declaration).
	for {
		var mods Modifiers
		if pending != nil {
			mods, pending = *pending, nil
		} else {
			if p.atEOF() {
				break
			}
			if p.eat(TSemicolon) {
				continue
			}
			mods = p.modifiers()
		}
		if (p.isIdentText(0, "open") && p.isIdentText(1, "module")) || p.isIdentText(0, "module") {
			isOpen := p.isIdentText(0, "open")
			if isOpen {
				p.bump()
			}
			p.bump()
			if m, ok := p.moduleDeclRest(isOpen); ok {
				u.Module = m
			} else {
				for !p.atEOF() && !p.at(TLBrace) {
					p.bump()
				}
				if p.at(TLBrace) {
					p.skipBalanced()
				}
			}
			continue
		}
		if kind, ok := p.atTypeDeclStart(); ok {
			if t, ok := p.typeDecl(mods, kind); ok {
				u.Types = append(u.Types, t)
			} else {
				p.recoverMember()
			}
			continue
		}
		if p.atEOF() {
			break
		}
		if p.atKw(KwImport) {
			p.errorHere("import after type declaration")
			p.recoverMember()
			continue
		}
		// Not a type declaration (e.g. members of an implicitly declared class): skip.
		p.errorHere("expected a type declaration")
		if p.at(TRBrace) {
			p.bump()
		} else {
			p.recoverMember()
		}
	}
	return u
}

func (p *parser) importRest() (ImportDecl, bool) {
	kind := ImportType
	if p.eatKw(KwStatic) {
		kind = ImportStatic
	} else if p.isIdentText(0, "module") && p.kind(1) == TIdentifier {
		p.bump()
		kind = ImportModule
	}
	first, ok := p.ident()
	if !ok {
		return ImportDecl{}, false
	}
	d := ImportDecl{Kind: kind, Name: []Ident{first}}
	for p.eat(TDot) {
		if p.eat(TStar) {
			d.OnDemand = true
			break
		}
		n, ok := p.ident()
		if !ok {
			return ImportDecl{}, false
		}
		d.Name = append(d.Name, n)
	}
	// JavaParserUtil.semicolon of PSI's import statement parser: a missing `;` is an error on
	// the statement, which is kept; parsing goes on at the next token.
	if !p.eat(TSemicolon) {
		p.errorHere("expected ';'")
	}
	return d, true
}

func dotted(name []Ident) string {
	parts := make([]string, len(name))
	for i, n := range name {
		parts[i] = n.Name.String()
	}
	return strings.Join(parts, ".")
}

// moduleDeclRest is `name { directive* }` after `[open] module`.
func (p *parser) moduleDeclRest(isOpen bool) (*ModuleDecl, bool) {
	name, ok := p.qualifiedName()
	if !ok {
		return nil, false
	}
	if _, ok := p.expect(TLBrace, "`{`"); !ok {
		return nil, false
	}
	m := &ModuleDecl{Name: dotted(name), IsOpen: isOpen}
	for !p.atEOF() && !p.at(TRBrace) {
		ok := true
		switch {
		case p.isIdentText(0, "requires"):
			p.bump()
			var transitive, static bool
			// `transitive` is a modifier unless it is the module name (`requires transitive;`).
			for {
				if p.isIdentText(0, "transitive") && p.tok(1).Kind != TSemicolon && p.tok(1).Kind != TDot {
					p.bump()
					transitive = true
				} else if p.eatKw(KwStatic) {
					static = true
				} else {
					break
				}
			}
			var n []Ident
			if n, ok = p.qualifiedName(); ok {
				m.Requires = append(m.Requires, ModuleRequires{dotted(n), transitive, static})
			}
		case p.isIdentText(0, "exports"):
			p.bump()
			var n []Ident
			if n, ok = p.qualifiedName(); ok {
				var to []string
				if p.isIdentText(0, "to") {
					p.bump()
					var t []Ident
					if t, ok = p.qualifiedName(); ok {
						to = append(to, dotted(t))
						for ok && p.eat(TComma) {
							if t, ok = p.qualifiedName(); ok {
								to = append(to, dotted(t))
							}
						}
					}
				}
				if ok {
					m.Exports = append(m.Exports, ModuleExports{dotted(n), to})
				}
			}
		default:
			// opens, uses, provides: not modeled.
			for !p.atEOF() && !p.at(TSemicolon) && !p.at(TRBrace) {
				p.bump()
			}
		}
		if !ok {
			for !p.atEOF() && !p.at(TSemicolon) && !p.at(TRBrace) {
				p.bump()
			}
		}
		p.eat(TSemicolon)
	}
	if _, ok := p.expect(TRBrace, "`}`"); !ok {
		return nil, false
	}
	return m, true
}

func (p *parser) qualifiedName() ([]Ident, bool) {
	first, ok := p.ident()
	if !ok {
		return nil, false
	}
	name := []Ident{first}
	for p.at(TDot) && p.tok(1).Kind == TIdentifier {
		p.bump()
		n, ok := p.ident()
		if !ok {
			return nil, false
		}
		name = append(name, n)
	}
	return name, true
}

// ---------------------------------------------------------------------------- modifiers

// contextualModifierFollows: the contextual keyword at the current position is a modifier.
func (p *parser) contextualModifierFollows(n int) bool {
	t := p.tok(n)
	switch t.Kind {
	case TAt:
		return true
	case TKeyword:
		switch t.Keyword {
		case KwClass, KwInterface, KwAbstract, KwPublic, KwProtected, KwPrivate, KwStatic, KwFinal, KwStrictfp, KwEnum:
			return true
		}
	case TIdentifier:
		switch p.text_(t) {
		case "sealed", "non", "record", "value":
			return true
		}
	}
	return false
}

func (p *parser) modifiers() Modifiers {
	m := Modifiers{DeprecatedDoc: p.cur().DeprecatedDoc}
	for {
		t := *p.cur()
		if t.Kind == TAt && p.tok(1).Keyword != KwInterface {
			a, ok := p.annotation()
			if !ok {
				break
			}
			m.Annotations = append(m.Annotations, a)
			continue
		}
		if flag := modifierKeyword(t.Keyword); flag != 0 {
			// `default` starts a switch label or annotation default elsewhere, never here.
			m.Flags |= flag
			p.bump()
			continue
		}
		if t.Kind == TIdentifier {
			text := p.text_(&t)
			if text == "sealed" && p.contextualModifierFollows(1) {
				m.Flags |= ModSealed
				p.bump()
				continue
			}
			if text == "non" && p.kind(1) == TMinus && p.isIdentText(2, "sealed") && t.AdjacentToNext && p.tok(1).AdjacentToNext {
				m.Flags |= ModNonSealed
				p.bump()
				p.bump()
				p.bump()
				continue
			}
			if text == "value" && p.contextualModifierFollows(1) && !p.isIdentText(1, "value") {
				m.Flags |= ModValue
				p.bump()
				continue
			}
		}
		break
	}
	return m
}

func (p *parser) annotation() (AnnotationAst, bool) {
	at, ok := p.expect(TAt, "'@'")
	if !ok {
		return AnnotationAst{}, false
	}
	// `@()`: IntelliJ's Java parser recovers with an annotation without a name reference
	// (the declaration stays; javaClassWithEmptyAnnotationName.kt).
	var name []Ident
	if !p.at(TLParen) {
		if name, ok = p.qualifiedName(); !ok {
			return AnnotationAst{}, false
		}
	}
	var args []AnnotationArgumentAst
	if p.at(TLParen) {
		p.bump()
		if !p.at(TRParen) {
			if p.atIdent() && p.kind(1) == TEq {
				for {
					n, ok := p.ident()
					if !ok {
						return AnnotationAst{}, false
					}
					if _, ok := p.expect(TEq, "'='"); !ok {
						return AnnotationAst{}, false
					}
					v, ok := p.expr()
					if !ok {
						return AnnotationAst{}, false
					}
					args = append(args, AnnotationArgumentAst{Name: &n, Value: v})
					if !p.eat(TComma) {
						break
					}
				}
			} else {
				v, ok := p.expr()
				if !ok {
					return AnnotationAst{}, false
				}
				args = append(args, AnnotationArgumentAst{Value: v})
			}
		}
		if _, ok := p.expect(TRParen, "')'"); !ok {
			return AnnotationAst{}, false
		}
	}
	return AnnotationAst{Name: name, Arguments: args, Span: p.spanFrom(at.Start)}, true
}

func (p *parser) annotations() ([]AnnotationAst, bool) {
	var out []AnnotationAst
	for p.at(TAt) && p.tok(1).Keyword != KwInterface {
		a, ok := p.annotation()
		if !ok {
			return nil, false
		}
		out = append(out, a)
	}
	return out, true
}

// ---------------------------------------------------------------------------- type declarations

func (p *parser) atTypeDeclStart() (TypeDeclKind, bool) {
	t := p.cur()
	switch {
	case t.Keyword == KwClass:
		return DeclClass, true
	case t.Keyword == KwInterface:
		return DeclInterface, true
	case t.Keyword == KwEnum:
		return DeclEnum, true
	case t.Kind == TAt && p.tok(1).Keyword == KwInterface:
		return DeclAnnotation, true
	case p.isIdentText(0, "record") && p.kind(1) == TIdentifier && (p.kind(2) == TLParen || p.kind(2) == TLt):
		return DeclRecord, true
	}
	return 0, false
}

func (p *parser) typeDecl(mods Modifiers, kind TypeDeclKind) (*TypeDecl, bool) {
	if !p.enterNested("type declaration") {
		p.depth--
		return nil, false
	}
	d, ok := p.typeDeclInner(mods, kind)
	p.depth--
	return d, ok
}

func (p *parser) typeDeclInner(mods Modifiers, kind TypeDeclKind) (*TypeDecl, bool) {
	start := p.cur().Start
	if kind == DeclAnnotation {
		p.bump()
	}
	p.bump()
	name, ok := p.ident()
	if !ok {
		return nil, false
	}
	d := &TypeDecl{Kind: kind, Modifiers: mods, Name: name}
	if p.at(TLt) {
		if d.TypeParameters, ok = p.typeParameters(); !ok {
			return nil, false
		}
	}
	if kind == DeclRecord {
		if d.RecordComponents, ok = p.parameters(); !ok {
			return nil, false
		}
	}
	for {
		var list []TypeAst
		switch {
		case p.eatKw(KwExtends):
			if list, ok = p.typeList(); !ok {
				return nil, false
			}
			d.Extends = append(d.Extends, list...)
		case p.eatKw(KwImplements):
			if list, ok = p.typeList(); !ok {
				return nil, false
			}
			d.Implements = append(d.Implements, list...)
		case p.isIdentText(0, "permits"):
			p.bump()
			d.HasPermits = true
			if list, ok = p.typeList(); !ok {
				return nil, false
			}
			d.Permits = append(d.Permits, list...)
		default:
			goto body
		}
	}
body:
	if p.eat(TLBrace) {
		d.Members = p.classBody(kind)
	} else {
		// Keep the header (PSI does too); the body is missing.
		p.errorHere("expected '{'")
	}
	d.Span = p.spanFrom(start)
	return d, true
}

func (p *parser) typeList() ([]TypeAst, bool) {
	t, ok := p.typeRequired()
	if !ok {
		return nil, false
	}
	out := []TypeAst{t}
	for p.eat(TComma) {
		if t, ok = p.typeRequired(); !ok {
			return nil, false
		}
		out = append(out, t)
	}
	return out, true
}

// classBody is after `{`; consumes the closing `}`.
func (p *parser) classBody(kind TypeDeclKind) []Member {
	var members []Member
	if kind == DeclEnum {
		p.enumConstants(&members)
	}
	for {
		if p.eat(TRBrace) {
			break
		}
		if p.atEOF() {
			p.errorHere("expected '}'")
			break
		}
		before := p.pos
		if !p.member(kind, &members) {
			p.recoverMember()
		}
		if p.pos == before {
			// No progress (e.g. a stray token recovery stopped at): drop it.
			p.errorHere("unexpected token")
			p.bump()
		}
	}
	return members
}

func (p *parser) enumConstants(members *[]Member) {
	for {
		if p.eat(TSemicolon) || p.at(TRBrace) || p.atEOF() {
			return
		}
		start := p.cur().Start
		save := p.pos
		mods := p.modifiers()
		// A member where a constant was expected (the `;` ending the constants is missing):
		// leave it to the member parser.
		k1 := p.kind(1)
		looksLikeConstant := mods.Flags == 0 && p.atIdent() &&
			(k1 == TComma || k1 == TSemicolon || k1 == TLParen || k1 == TLBrace || k1 == TRBrace)
		if !looksLikeConstant && p.atIdent() {
			p.errorHere("expected enum constant")
			p.pos = save
			return
		}
		if !p.atIdent() {
			// Not a constant: the member section started without `;` (an error), or garbage.
			p.errorHere("expected enum constant")
			if mods.Flags != 0 || len(mods.Annotations) > 0 {
				p.recoverMember()
			}
			return
		}
		name, ok := p.ident()
		if !ok {
			return
		}
		if p.at(TLParen) && !p.skipBalanced() {
			return
		}
		if p.at(TLBrace) && !p.skipBalanced() {
			return
		}
		*members = append(*members, Member{EnumConstant: &EnumConstantDecl{Modifiers: mods, Name: name, Span: p.spanFrom(start)}})
		if !p.eat(TComma) {
			if !p.eat(TSemicolon) && !p.at(TRBrace) {
				p.errorHere("expected ',', ';' or '}'")
			}
			return
		}
	}
}

func (p *parser) member(kind TypeDeclKind, members *[]Member) bool {
	if p.eat(TSemicolon) {
		return true
	}
	// Initializer blocks.
	if p.at(TLBrace) {
		return p.skipBalanced()
	}
	if p.atKw(KwStatic) && p.kind(1) == TLBrace {
		p.bump()
		return p.skipBalanced()
	}
	start := p.cur().Start
	mods := p.modifiers()
	if k, ok := p.atTypeDeclStart(); ok {
		t, ok := p.typeDecl(mods, k)
		if !ok {
			return false
		}
		*members = append(*members, Member{Type: t})
		return true
	}
	var tps []TypeParameterAst
	if p.at(TLt) {
		var ok bool
		if tps, ok = p.typeParameters(); !ok {
			return false
		}
	}
	// Constructor: `Name (`; compact canonical constructor: `Name {` in a record.
	if p.atIdent() && p.kind(1) == TLParen {
		name, ok := p.ident()
		if !ok {
			return false
		}
		params, ok := p.parameters()
		if !ok {
			return false
		}
		return p.methodRest(mods, tps, nil, name, params, false, start, members)
	}
	if kind == DeclRecord && p.atIdent() && p.kind(1) == TLBrace {
		name, ok := p.ident()
		if !ok {
			return false
		}
		return p.methodRest(mods, tps, nil, name, nil, true, start, members)
	}
	ty, ok := p.typeRequired()
	if !ok {
		return false
	}
	name, ok := p.ident()
	if !ok {
		return false
	}
	if p.at(TLParen) {
		params, ok := p.parameters()
		if !ok {
			return false
		}
		return p.methodRest(mods, tps, &ty, name, params, false, start, members)
	}
	if len(tps) > 0 {
		p.errorHere("expected '('")
		return false
	}
	// Field declarators.
	for {
		fty, ok := p.declaratorDims(ty)
		if !ok {
			return false
		}
		var init *Expr
		if p.eat(TEq) {
			e, ok := p.expr()
			if !ok {
				return false
			}
			init = &e
		}
		*members = append(*members, Member{Field: &FieldDecl{Modifiers: mods, Type: fty, Name: name, Initializer: init, Span: p.spanFrom(start)}})
		if p.eat(TComma) {
			if name, ok = p.ident(); !ok {
				return false
			}
			continue
		}
		if !p.eat(TSemicolon) {
			p.errorHere("expected ';'")
		}
		return true
	}
}

func (p *parser) methodRest(mods Modifiers, tps []TypeParameterAst, ret *TypeAst, name Ident, params []ParameterAst, compact bool, start uint32, members *[]Member) bool {
	if ret != nil {
		t, ok := p.declaratorDims(*ret)
		if !ok {
			return false
		}
		ret = &t
	}
	if p.eatKw(KwThrows) {
		if _, ok := p.typeList(); !ok {
			return false
		}
	}
	var def *Expr
	if p.atKw(KwDefault) {
		p.bump()
		e, ok := p.expr()
		if !ok {
			return false
		}
		def = &e
	}
	hasBody := false
	if p.at(TLBrace) {
		if !p.skipBalanced() {
			return false
		}
		hasBody = true
	} else if !p.eat(TSemicolon) {
		// Keep the method; recovery continues with the next member.
		p.errorHere("expected ';' or method body")
	}
	*members = append(*members, Member{Method: &MethodDecl{
		Modifiers: mods, TypeParameters: tps, ReturnType: ret, Name: name, Parameters: params,
		IsCompactConstructor: compact, DefaultValue: def, HasBody: hasBody, Span: p.spanFrom(start),
	}})
	return true
}

// declaratorDims applies the dimensions after a declarator (`int a[]`, `int m()[]`): JLS 10.2
// makes them the outermost array levels.
func (p *parser) declaratorDims(t TypeAst) (TypeAst, bool) {
	dims, ok := p.dims()
	if !ok {
		return TypeAst{}, false
	}
	return wrapDims(t, dims), true
}

func (p *parser) typeParameters() ([]TypeParameterAst, bool) {
	if _, ok := p.expect(TLt, "'<'"); !ok {
		return nil, false
	}
	var out []TypeParameterAst
	for {
		as, ok := p.annotations()
		if !ok {
			return nil, false
		}
		name, ok := p.ident()
		if !ok {
			return nil, false
		}
		tp := TypeParameterAst{Annotations: as, Name: name}
		if p.eatKw(KwExtends) {
			b, ok := p.typeRequired()
			if !ok {
				return nil, false
			}
			tp.Bounds = append(tp.Bounds, b)
			for p.eat(TAmp) {
				if b, ok = p.typeRequired(); !ok {
					return nil, false
				}
				tp.Bounds = append(tp.Bounds, b)
			}
		}
		out = append(out, tp)
		if !p.eat(TComma) {
			break
		}
	}
	if _, ok := p.expect(TGt, "'>'"); !ok {
		return nil, false
	}
	return out, true
}

// parameters is `( params )`. Receiver parameters (`Foo this`, `Outer.this`) are dropped, as
// in PSI.
func (p *parser) parameters() ([]ParameterAst, bool) {
	if _, ok := p.expect(TLParen, "'('"); !ok {
		return nil, false
	}
	var out []ParameterAst
	if p.eat(TRParen) {
		return out, true
	}
	for {
		start := p.cur().Start
		mods := p.modifiers()
		// The PSI parser also takes a wildcard as the type of a parameter (`void foo(? extends
		// String x)`, not valid Java); the Java model converts it to its bound.
		ty, ok := p.typeOrWildcard()
		if !ok {
			return nil, false
		}
		varargs := false
		// `Type @A ... name`: annotations before the ellipsis annotate the vararg level.
		save := p.pos
		vas, ok := p.annotations()
		if !ok {
			return nil, false
		}
		if p.eat(TEllipsis) {
			varargs = true
			c := ty
			ty = TypeAst{Kind: TyArray, Component: &c, Annotations: vas}
		} else {
			p.pos = save
		}
		if p.atKw(KwThis) {
			p.bump()
		} else if p.atIdent() && p.kind(1) == TDot && p.tok(2).Keyword == KwThis {
			p.bump()
			p.bump()
			p.bump()
		} else {
			name, ok := p.ident()
			if !ok {
				return nil, false
			}
			if ty, ok = p.declaratorDims(ty); !ok {
				return nil, false
			}
			out = append(out, ParameterAst{Modifiers: mods, Type: ty, IsVarargs: varargs, Name: name, Span: p.spanFrom(start)})
		}
		if !p.eat(TComma) {
			break
		}
	}
	if _, ok := p.expect(TRParen, "')'"); !ok {
		return nil, false
	}
	return out, true
}

// ---------------------------------------------------------------------------- types

func (p *parser) typeRequired() (TypeAst, bool) {
	t, found, ok := p.ty()
	if !ok {
		return TypeAst{}, false
	}
	if !found {
		p.errorHere("expected type")
		return TypeAst{}, false
	}
	return t, true
}

// ty is `Annotation* (PrimitiveType | ClassType) Dims?`: found false (position restored) when
// not at a type; ok false after a partial type (error recorded).
func (p *parser) ty() (t TypeAst, found, ok bool) {
	if !p.enterNested("type") {
		p.depth--
		return TypeAst{}, false, false
	}
	t, found, ok = p.tyInner()
	p.depth--
	return t, found, ok
}

func (p *parser) tyInner() (t TypeAst, found, ok bool) {
	save := p.pos
	as, ok := p.annotations()
	if !ok {
		return TypeAst{}, false, false
	}
	start := p.cur().Start
	var base TypeAst
	if prim, isPrim := primitiveKeyword(p.cur().Keyword); isPrim {
		p.bump()
		base = TypeAst{Kind: TyPrimitive, Prim: prim, Annotations: as, Span: p.spanFrom(start)}
	} else if p.atIdent() {
		var parts []TypePart
		partAnnotations := as
		for {
			name, ok := p.ident()
			if !ok {
				return TypeAst{}, false, false
			}
			part := TypePart{Annotations: partAnnotations, Name: name}
			partAnnotations = nil
			if p.at(TLt) {
				if part.TypeArguments, ok = p.typeArguments(); !ok {
					return TypeAst{}, false, false
				}
				part.HasTypeArguments = true
			}
			parts = append(parts, part)
			// `.` Annotation* Identifier continues the type (not `.class`, `.this`, `...`).
			if p.at(TDot) {
				saveDot, errs := p.pos, len(p.errors)
				p.bump()
				if as, ok := p.annotations(); ok && p.at(TIdentifier) {
					partAnnotations = as
					continue
				}
				p.errors = p.errors[:errs]
				p.pos = saveDot
			}
			break
		}
		base = TypeAst{Kind: TyClass, Parts: parts, Span: p.spanFrom(start)}
	} else {
		p.pos = save
		return TypeAst{}, false, true
	}
	dims, ok := p.dims()
	if !ok {
		return TypeAst{}, false, false
	}
	return wrapDims(base, dims), true, true
}

// dims is `(Annotation* [ ])*`; annotations not followed by `[` are left unconsumed.
func (p *parser) dims() ([][]AnnotationAst, bool) {
	var dims [][]AnnotationAst
	for {
		save := p.pos
		as, ok := p.annotations()
		if !ok {
			return nil, false
		}
		if p.at(TLBracket) && p.kind(1) == TRBracket {
			p.bump()
			p.bump()
			dims = append(dims, as)
		} else {
			p.pos = save
			return dims, true
		}
	}
}

// typeOrWildcard is a type, or a wildcard `Annotation* ? [extends | super Type]`.
func (p *parser) typeOrWildcard() (TypeAst, bool) {
	start := p.cur().Start
	save := p.pos
	as, ok := p.annotations()
	if !ok {
		return TypeAst{}, false
	}
	if !p.eat(TQuestion) {
		p.pos = save
		return p.typeRequired()
	}
	w := TypeAst{Kind: TyWildcard, Annotations: as}
	if p.atKw(KwExtends) || p.atKw(KwSuper) {
		w.IsExtends = p.atKw(KwExtends)
		p.bump()
		b, ok := p.typeRequired()
		if !ok {
			return TypeAst{}, false
		}
		w.Bound = &b
	}
	w.Span = p.spanFrom(start)
	return w, true
}

func (p *parser) typeArguments() ([]TypeAst, bool) {
	if _, ok := p.expect(TLt, "'<'"); !ok {
		return nil, false
	}
	out := []TypeAst{}
	if p.eat(TGt) {
		return out, true
	}
	for {
		t, ok := p.typeOrWildcard()
		if !ok {
			return nil, false
		}
		out = append(out, t)
		if !p.eat(TComma) {
			break
		}
	}
	if _, ok := p.expect(TGt, "'>'"); !ok {
		return nil, false
	}
	return out, true
}

// ---------------------------------------------------------------------------- expressions

func (p *parser) enter() bool { return p.enterNested("expression") }

// enterNested counts one level of recursion (expressions, types and type declarations share
// the budget); past maxDepth it records an error. Callers decrement depth in both cases.
func (p *parser) enterNested(what string) bool {
	p.depth++
	if p.depth > maxDepth {
		p.errorHere(what + " nesting too deep")
		return false
	}
	return true
}

var other = Expr{Kind: EOther}

func (p *parser) expr() (Expr, bool) {
	if !p.enter() {
		p.depth--
		return Expr{}, false
	}
	e, ok := p.exprInner()
	p.depth--
	return e, ok
}

func (p *parser) exprInner() (Expr, bool) {
	// Lambdas: `x ->`, `(...) ->`.
	if p.atIdent() && p.kind(1) == TArrow {
		p.bump()
		p.bump()
		return other, p.lambdaBody()
	}
	if p.at(TLParen) {
		if c, ok := p.matchingClose(0); ok && c+1 < len(p.tokens) && p.tokens[c+1].Kind == TArrow {
			p.pos = c + 2
			return other, p.lambdaBody()
		}
	}
	if p.at(TLBrace) {
		return p.arrayInitializer()
	}
	lhs, ok := p.conditional()
	if !ok {
		return Expr{}, false
	}
	// Assignment (only in odd initializers like `int a = b = 1`).
	if p.at(TEq) || p.at(TAssignOp) || p.atShiftAssign() {
		for !p.at(TEq) && !p.at(TAssignOp) {
			p.bump()
		}
		p.bump()
		if _, ok := p.expr(); !ok {
			return Expr{}, false
		}
		return other, true
	}
	return lhs, true
}

func (p *parser) atShiftAssign() bool {
	// `>>=` / `>>>=` lex as `>` `>` (`>`) `>=`... i.e. `>` tokens followed by `=` adjacent.
	if !p.at(TGt) || !p.cur().AdjacentToNext {
		return false
	}
	n := 1
	for p.kind(n) == TGt && p.tok(n).AdjacentToNext && n < 3 {
		n++
	}
	return n >= 2 && p.kind(n) == TEq
}

func (p *parser) lambdaBody() bool {
	if p.at(TLBrace) {
		return p.skipBalanced()
	}
	_, ok := p.expr()
	return ok
}

func (p *parser) arrayInitializer() (Expr, bool) {
	if _, ok := p.expect(TLBrace, "'{'"); !ok {
		return Expr{}, false
	}
	e := Expr{Kind: EArrayInit, Elements: []Expr{}}
	for {
		if p.eat(TRBrace) {
			break
		}
		x, ok := p.expr()
		if !ok {
			return Expr{}, false
		}
		e.Elements = append(e.Elements, x)
		if !p.eat(TComma) {
			if _, ok := p.expect(TRBrace, "'}'"); !ok {
				return Expr{}, false
			}
			break
		}
	}
	return e, true
}

func (p *parser) conditional() (Expr, bool) {
	cond, ok := p.binary(0)
	if !ok {
		return Expr{}, false
	}
	if p.eat(TQuestion) {
		then, ok := p.expr()
		if !ok {
			return Expr{}, false
		}
		if _, ok := p.expect(TColon, "':'"); !ok {
			return Expr{}, false
		}
		els, ok := p.expr()
		if !ok {
			return Expr{}, false
		}
		return Expr{Kind: EConditional, Cond: &cond, Then: &then, Else: &els}, true
	}
	return cond, true
}

// binaryOp is the binary operator at the current position with its precedence level and token
// count (ok false: none).
func (p *parser) binaryOp() (op BinaryOp, level uint8, n int, ok bool) {
	switch p.cur().Kind {
	case TBarBar:
		return BOr, 1, 1, true
	case TAmpAmp:
		return BAnd, 2, 1, true
	case TBar:
		return BBitOr, 3, 1, true
	case TCaret:
		return BBitXor, 4, 1, true
	case TAmp:
		return BBitAnd, 5, 1, true
	case TEqEq:
		return BEq, 6, 1, true
	case TBangEq:
		return BNe, 6, 1, true
	case TLt:
		return BLt, 7, 1, true
	case TLtEq:
		return BLe, 7, 1, true
	case TGt:
		if p.atShiftAssign() {
			return 0, 0, 0, false
		}
		adj := func(n int) bool { return p.tok(n).AdjacentToNext }
		switch {
		case adj(0) && p.kind(1) == TGt:
			if adj(1) && p.kind(2) == TGt {
				return BUShr, 8, 3, true
			}
			return BShr, 8, 2, true
		case adj(0) && p.kind(1) == TEq:
			return BGe, 7, 2, true
		}
		return BGt, 7, 1, true
	case TLtLt:
		return BShl, 8, 1, true
	case TPlus:
		return BAdd, 9, 1, true
	case TMinus:
		return BSub, 9, 1, true
	case TStar:
		return BMul, 10, 1, true
	case TSlash:
		return BDiv, 10, 1, true
	case TPercent:
		return BRem, 10, 1, true
	}
	return 0, 0, 0, false
}

// binary is precedence climbing; equal-precedence operators are collected into one flat chain
// so that long concatenations do not nest.
func (p *parser) binary(minLevel uint8) (Expr, bool) {
	if !p.enter() {
		p.depth--
		return Expr{}, false
	}
	e, ok := p.binaryInner(minLevel)
	p.depth--
	return e, ok
}

func (p *parser) binaryInner(minLevel uint8) (Expr, bool) {
	lhs, ok := p.unary()
	if !ok {
		return Expr{}, false
	}
	for {
		// `instanceof` binds at the relational level and is never constant.
		if p.atKw(KwInstanceof) && minLevel < 7 {
			p.bump()
			p.eatKw(KwFinal)
			if _, ok := p.typeRequired(); !ok {
				return Expr{}, false
			}
			if p.at(TLParen) && !p.skipBalanced() {
				return Expr{}, false
			}
			if p.atIdent() {
				p.bump()
			}
			lhs = other
			continue
		}
		_, level, _, ok := p.binaryOp()
		if !ok || level <= minLevel {
			break
		}
		var rest []BinaryRest
		for {
			op2, level2, n2, ok := p.binaryOp()
			if !ok || level2 != level {
				break
			}
			for range n2 {
				p.bump()
			}
			rhs, ok := p.binary(level)
			if !ok {
				return Expr{}, false
			}
			rest = append(rest, BinaryRest{op2, rhs})
		}
		first := lhs
		lhs = Expr{Kind: EBinary, Operand: &first, Rest: rest}
	}
	return lhs, true
}

func (p *parser) unary() (Expr, bool) {
	if !p.enter() {
		p.depth--
		return Expr{}, false
	}
	e, ok := p.unaryInner()
	p.depth--
	return e, ok
}

func (p *parser) unaryInner() (Expr, bool) {
	var op UnaryOp
	isOp := true
	switch p.kind(0) {
	case TPlus:
		op = UPlus
	case TMinus:
		op = UMinus
	case TTilde:
		op = UBitNot
	case TBang:
		op = UNot
	default:
		isOp = false
	}
	if isOp {
		p.bump()
		x, ok := p.unary()
		if !ok {
			return Expr{}, false
		}
		return Expr{Kind: EUnary, UnOp: op, Operand: &x}, true
	}
	if p.at(TPlusPlus) || p.at(TMinusMinus) {
		p.bump()
		if _, ok := p.unary(); !ok {
			return Expr{}, false
		}
		return other, true
	}
	if p.at(TLParen) {
		cast, isCast, ok := p.tryCast()
		if !ok {
			return Expr{}, false
		}
		if isCast {
			return cast, true
		}
	}
	return p.postfix()
}

// tryCast is `( Type ) operand` per javac's paren analysis: a primitive type cast takes any
// unary operand; a reference type cast only one that cannot be a binary operator's right side.
func (p *parser) tryCast() (e Expr, isCast, ok bool) {
	save, errs := p.pos, len(p.errors)
	restore := func() (Expr, bool, bool) {
		p.errors = p.errors[:errs]
		p.pos = save
		return Expr{}, false, true
	}
	p.bump()
	t, found, ok := p.ty()
	if !ok || !found {
		return restore()
	}
	// Intersection casts `(A & B)`.
	for p.at(TAmp) {
		p.bump()
		if _, found, ok := p.ty(); !ok || !found {
			return restore()
		}
	}
	if !p.at(TRParen) {
		return restore()
	}
	isPrimitive := t.Kind == TyPrimitive
	next := *p.tok(1)
	castable := false
	switch next.Kind {
	case TIdentifier, TIntLiteral, TLongLiteral, TFloatLiteral, TDoubleLiteral, TCharLiteral, TStringLiteral,
		TTextBlock, TLParen, TBang, TTilde, TAt:
		castable = true
	case TKeyword:
		castable = next.Keyword != KwInstanceof
	case TPlus, TMinus, TPlusPlus, TMinusMinus:
		castable = isPrimitive
	}
	if !castable {
		return restore()
	}
	p.bump()
	// A cast operand may be a lambda: `(Runnable) () -> {}`.
	lambda := p.atIdent() && p.kind(1) == TArrow
	if p.at(TLParen) {
		if c, ok := p.matchingClose(0); ok && c+1 < len(p.tokens) && p.tokens[c+1].Kind == TArrow {
			lambda = true
		}
	}
	var operand Expr
	if lambda {
		operand, ok = p.expr()
	} else {
		operand, ok = p.unary()
	}
	if !ok {
		return Expr{}, false, false
	}
	return Expr{Kind: ECast, Type: &t, Operand: &operand}, true, true
}

func (p *parser) literal(kind LiteralKind) Expr {
	t := p.bump()
	return Expr{Kind: ELiteral, Lit: kind, Span: Span{t.Start, t.End}}
}

func (p *parser) postfix() (Expr, bool) {
	e, ok := p.primary()
	if !ok {
		return Expr{}, false
	}
	// Any selector, call, index, method reference or postfix operator yields a non-constant.
	for {
		switch p.kind(0) {
		case TDot:
			p.bump()
			if p.at(TLt) {
				if _, ok := p.typeArguments(); !ok {
					return Expr{}, false
				}
			}
			if p.eatKw(KwNew) {
				if !p.creatorRest() {
					return Expr{}, false
				}
			} else if p.atIdent() || p.atKw(KwThis) || p.atKw(KwSuper) || p.atKw(KwClass) {
				p.bump()
				if p.at(TLParen) && !p.skipBalanced() {
					return Expr{}, false
				}
			} else {
				p.errorHere("expected member name")
				return Expr{}, false
			}
			e = other
		case TLBracket:
			if !p.skipBalanced() {
				return Expr{}, false
			}
			e = other
		case TPlusPlus, TMinusMinus:
			p.bump()
			e = other
		case TColonColon:
			p.bump()
			if p.at(TLt) {
				if _, ok := p.typeArguments(); !ok {
					return Expr{}, false
				}
			}
			if !p.eatKw(KwNew) {
				if _, ok := p.ident(); !ok {
					return Expr{}, false
				}
			}
			e = other
		default:
			return e, true
		}
	}
}

func (p *parser) primary() (Expr, bool) {
	t := *p.cur()
	switch t.Kind {
	case TIntLiteral:
		return p.literal(LitInt), true
	case TLongLiteral:
		return p.literal(LitLong), true
	case TFloatLiteral:
		return p.literal(LitFloat), true
	case TDoubleLiteral:
		return p.literal(LitDouble), true
	case TCharLiteral:
		return p.literal(LitChar), true
	case TStringLiteral:
		return p.literal(LitString), true
	case TTextBlock:
		return p.literal(LitTextBlock), true
	case TLParen:
		p.bump()
		inner, ok := p.expr()
		if !ok {
			return Expr{}, false
		}
		if _, ok := p.expect(TRParen, "')'"); !ok {
			return Expr{}, false
		}
		return Expr{Kind: EParen, Operand: &inner}, true
	case TLBrace:
		return p.arrayInitializer()
	case TAt:
		a, ok := p.annotation()
		if !ok {
			return Expr{}, false
		}
		return Expr{Kind: EAnnotation, Annotation: &a}, true
	case TIdentifier:
		return p.namePrimary()
	case TKeyword:
		switch t.Keyword {
		case KwTrue:
			return p.literal(LitTrue), true
		case KwFalse:
			return p.literal(LitFalse), true
		case KwNull:
			return p.literal(LitNull), true
		case KwUnderscore:
			return p.namePrimary()
		case KwThis, KwSuper:
			p.bump()
			if p.at(TLParen) && !p.skipBalanced() {
				return Expr{}, false
			}
			return other, true
		case KwNew:
			p.bump()
			return other, p.creatorRest()
		case KwSwitch:
			p.bump()
			if p.at(TLParen) && !p.skipBalanced() {
				return Expr{}, false
			}
			if p.at(TLBrace) && !p.skipBalanced() {
				return Expr{}, false
			}
			return other, true
		}
		if prim, ok := primitiveKeyword(t.Keyword); ok {
			// `int.class`, `int[].class`, `int[]::new`.
			p.bump()
			dims, ok := p.dims()
			if !ok {
				return Expr{}, false
			}
			ty := wrapDims(TypeAst{Kind: TyPrimitive, Prim: prim, Span: p.spanFrom(t.Start)}, dims)
			if p.at(TDot) && p.tok(1).Keyword == KwClass {
				p.bump()
				p.bump()
				return Expr{Kind: EClassLiteral, Type: &ty}, true
			}
			if p.at(TColonColon) {
				return other, true
			}
			p.errorHere("expected '.class'")
			return Expr{}, false
		}
	}
	p.errorHere("expected expression")
	return Expr{}, false
}

// namePrimary is `a.b.c`, `a.b.C.class`, `C[].class`, `a.b(...)`, `C<T>::m`.
func (p *parser) namePrimary() (Expr, bool) {
	start := p.cur().Start
	first, ok := p.ident()
	if !ok {
		return Expr{}, false
	}
	parts := []Ident{first}
	for p.at(TDot) && p.kind(1) == TIdentifier {
		p.bump()
		n, ok := p.ident()
		if !ok {
			return Expr{}, false
		}
		parts = append(parts, n)
	}
	// Class literal.
	if p.at(TDot) && p.tok(1).Keyword == KwClass {
		p.bump()
		p.bump()
		t := classTypeFromParts(parts, p.spanFrom(start))
		return Expr{Kind: EClassLiteral, Type: &t}, true
	}
	if p.at(TLBracket) && p.kind(1) == TRBracket {
		dims, ok := p.dims()
		if !ok {
			return Expr{}, false
		}
		t := wrapDims(classTypeFromParts(parts, p.spanFrom(start)), dims)
		if p.at(TDot) && p.tok(1).Keyword == KwClass {
			p.bump()
			p.bump()
			return Expr{Kind: EClassLiteral, Type: &t}, true
		}
		if p.at(TColonColon) {
			return other, true
		}
		p.errorHere("expected '.class'")
		return Expr{}, false
	}
	// Method call.
	if p.at(TLParen) {
		return other, p.skipBalanced()
	}
	// Generic type before `::` (`List<String>::size`).
	if p.at(TLt) {
		save, errs := p.pos, len(p.errors)
		if _, ok := p.typeArguments(); ok && p.at(TColonColon) {
			return other, true
		}
		p.errors = p.errors[:errs]
		p.pos = save
	}
	return Expr{Kind: EName, Names: parts}, true
}

// creatorRest is after `new`: `[TypeArgs] Type (Args [Body] | Dims [ArrayInit])`.
func (p *parser) creatorRest() bool {
	if p.at(TLt) {
		if _, ok := p.typeArguments(); !ok {
			return false
		}
	}
	if _, ok := p.annotations(); !ok {
		return false
	}
	if _, ok := primitiveKeyword(p.cur().Keyword); ok {
		p.bump()
	} else {
		// Class type, possibly with a diamond.
		for {
			if _, ok := p.annotations(); !ok {
				return false
			}
			if _, ok := p.ident(); !ok {
				return false
			}
			if p.at(TLt) {
				if _, ok := p.typeArguments(); !ok {
					return false
				}
			}
			if p.at(TDot) {
				p.bump()
				continue
			}
			break
		}
	}
	if p.at(TLParen) {
		if !p.skipBalanced() {
			return false
		}
		if p.at(TLBrace) && !p.skipBalanced() {
			return false
		}
		return true
	}
	anyDims := false
	for {
		if _, ok := p.annotations(); !ok {
			return false
		}
		if !p.at(TLBracket) {
			break
		}
		if !p.skipBalanced() {
			return false
		}
		anyDims = true
	}
	if !anyDims {
		p.errorHere("expected '(' or '['")
		return false
	}
	if p.at(TLBrace) && !p.skipBalanced() {
		return false
	}
	return true
}

// wrapDims: the leftmost `[]` is the outermost array level.
func wrapDims(t TypeAst, dims [][]AnnotationAst) TypeAst {
	for i := len(dims) - 1; i >= 0; i-- {
		c := t
		t = TypeAst{Kind: TyArray, Component: &c, Annotations: dims[i]}
	}
	return t
}

func classTypeFromParts(parts []Ident, span Span) TypeAst {
	ps := make([]TypePart, len(parts))
	for i, n := range parts {
		ps[i] = TypePart{Name: n}
	}
	return TypeAst{Kind: TyClass, Parts: ps, Span: span}
}
