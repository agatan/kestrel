// Package syntax is the Java source syntax of kestrel: lexer, declaration-level parser and tree.
// Port of crates/kestrel_java/src/syntax.
package syntax

// Java lexer (JLS 21, chapter 3), written from the specification.
//
// Produces significant tokens only; comments and whitespace are dropped, except that a token
// remembers whether a Javadoc comment containing `@deprecated` precedes it (for
// isDeprecatedInJavaDoc). `>` is always a single token: the parser joins adjacent `>`/`=` into
// shift and comparison operators where an expression needs them, which keeps generics simple.
// Unicode escapes (JLS 3.3) are translated up front by TranslateUnicodeEscapes.

import (
	"fmt"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf16"
	"unicode/utf8"
)

type TokenKind uint8

const (
	TIdentifier TokenKind = iota
	// TKeyword is a reserved keyword; which one is in Token.Keyword.
	TKeyword
	TIntLiteral
	TLongLiteral
	TFloatLiteral
	TDoubleLiteral
	TCharLiteral
	TStringLiteral
	TTextBlock
	TLParen
	TRParen
	TLBrace
	TRBrace
	TLBracket
	TRBracket
	TSemicolon
	TComma
	TDot
	TEllipsis
	TAt
	TColonColon
	TQuestion
	TColon
	TArrow
	TEq
	TGt
	TLt
	TBang
	TTilde
	TPlus
	TMinus
	TStar
	TSlash
	TAmp
	TBar
	TCaret
	TPercent
	TPlusPlus
	TMinusMinus
	TAmpAmp
	TBarBar
	TEqEq
	TBangEq
	TLtEq
	TLtLt
	// TAssignOp is a compound assignment other than `>>=`/`>>>=` (lexed as `>`,`>`,`>=`...).
	TAssignOp
	// TUnknown: characters that cannot start a token (reported, then skipped by the parser).
	TUnknown
	TEof
)

// Keyword is a reserved keyword (KwNone: not a keyword).
type Keyword uint8

const (
	KwNone Keyword = iota
	KwAbstract
	KwAssert
	KwBoolean
	KwBreak
	KwByte
	KwCase
	KwCatch
	KwChar
	KwClass
	KwConst
	KwContinue
	KwDefault
	KwDo
	KwDouble
	KwElse
	KwEnum
	KwExtends
	KwFinal
	KwFinally
	KwFloat
	KwFor
	KwGoto
	KwIf
	KwImplements
	KwImport
	KwInstanceof
	KwInt
	KwInterface
	KwLong
	KwNative
	KwNew
	KwPackage
	KwPrivate
	KwProtected
	KwPublic
	KwReturn
	KwShort
	KwStatic
	KwStrictfp
	KwSuper
	KwSwitch
	KwSynchronized
	KwThis
	KwThrow
	KwThrows
	KwTransient
	KwTry
	KwVoid
	KwVolatile
	KwWhile
	KwTrue
	KwFalse
	KwNull
	KwUnderscore
)

var keywords = map[string]Keyword{
	"abstract": KwAbstract, "assert": KwAssert, "boolean": KwBoolean, "break": KwBreak, "byte": KwByte,
	"case": KwCase, "catch": KwCatch, "char": KwChar, "class": KwClass, "const": KwConst,
	"continue": KwContinue, "default": KwDefault, "do": KwDo, "double": KwDouble, "else": KwElse,
	"enum": KwEnum, "extends": KwExtends, "final": KwFinal, "finally": KwFinally, "float": KwFloat,
	"for": KwFor, "goto": KwGoto, "if": KwIf, "implements": KwImplements, "import": KwImport,
	"instanceof": KwInstanceof, "int": KwInt, "interface": KwInterface, "long": KwLong,
	"native": KwNative, "new": KwNew, "package": KwPackage, "private": KwPrivate,
	"protected": KwProtected, "public": KwPublic, "return": KwReturn, "short": KwShort,
	"static": KwStatic, "strictfp": KwStrictfp, "super": KwSuper, "switch": KwSwitch,
	"synchronized": KwSynchronized, "this": KwThis, "throw": KwThrow, "throws": KwThrows,
	"transient": KwTransient, "try": KwTry, "void": KwVoid, "volatile": KwVolatile, "while": KwWhile,
	"true": KwTrue, "false": KwFalse, "null": KwNull, "_": KwUnderscore,
}

// Token is a significant token.
type Token struct {
	Kind    TokenKind
	Keyword Keyword
	// DeprecatedDoc: a `/** ... @deprecated ... */` comment appears between the previous token
	// and this one.
	DeprecatedDoc bool
	// AdjacentToNext: no whitespace or comment between this token and the next one (joins `>`
	// `>` into `>>`).
	AdjacentToNext bool
	Start, End     uint32
}

func (t *Token) Is(k TokenKind) bool      { return t.Kind == k }
func (t *Token) IsKeyword(k Keyword) bool { return t.Keyword == k && k != KwNone }

type LexError struct {
	Offset  uint32
	Message string
}

// TranslateUnicodeEscapes is JLS 3.3 as javac's UnicodeReader reads it: replaces `\uXXXX`
// escapes. A `\` starts an escape unless it follows an odd run of backslashes; a backslash
// produced by an escape counts in that run but does not end it (`\u005c\u005a` is `\Z`,
// `\u005c\\u0041` is `\\A`). ok is false when the text has no `\u`, the common case.
// Malformed escapes (also inside comments) are errors and left as written; lone surrogates
// stay written as `\uxxxx` (only valid inside literals, whose unescaping understands them).
func TranslateUnicodeEscapes(text string) (out string, errs []LexError, ok bool) {
	if !strings.Contains(text, `\u`) {
		return "", nil, false
	}
	var b strings.Builder
	b.Grow(len(text))
	var units []uint16
	flush := func() {
		for i := 0; i < len(units); i++ {
			u := units[i]
			switch {
			case utf16.IsSurrogate(rune(u)) && u < 0xDC00 && i+1 < len(units) && units[i+1] >= 0xDC00 && units[i+1] <= 0xDFFF:
				b.WriteRune(utf16.DecodeRune(rune(u), rune(units[i+1])))
				i++
			case utf16.IsSurrogate(rune(u)):
				fmt.Fprintf(&b, `\u%04x`, u)
			default:
				b.WriteRune(rune(u))
			}
		}
		units = units[:0]
	}
	wasBackslash, wasEscape := false, false
	for i := 0; i < len(text); {
		c := text[i]
		if c == '\\' && (!wasBackslash || wasEscape) && i+1 < len(text) && text[i+1] == 'u' {
			j := i + 1
			for j < len(text) && text[j] == 'u' {
				j++
			}
			if j+4 <= len(text) && isHex4(text[j:j+4]) {
				v, _ := strconv.ParseUint(text[j:j+4], 16, 16)
				units = append(units, uint16(v))
				wasBackslash, wasEscape = v == '\\' && !wasBackslash, true
				i = j + 4
				continue
			}
			errs = append(errs, LexError{Offset: uint32(i), Message: "illegal unicode escape"})
			flush()
			b.WriteString(text[i:j])
			wasBackslash, wasEscape = false, false
			i = j
			continue
		}
		flush()
		if c == '\\' && (!wasBackslash || wasEscape) {
			wasBackslash = !wasBackslash
		} else {
			wasBackslash = false
		}
		wasEscape = false
		n := utf8LenOf(c)
		end := min(i+n, len(text))
		b.WriteString(text[i:end])
		i = end
	}
	flush()
	return b.String(), errs, true
}

// isHex4: four hex digits exactly (JLS 3.3; the Rust lexer's from_str_radix also took a
// leading '+', which javac rejects).
func isHex4(s string) bool {
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F') {
			return false
		}
	}
	return true
}

func utf8LenOf(b byte) int {
	switch {
	case b < 0x80:
		return 1
	case b >= 0xC0 && b <= 0xDF:
		return 2
	case b >= 0xE0 && b <= 0xEF:
		return 3
	}
	return 4
}

type Lexed struct {
	Tokens []Token
	Errors []LexError
}

func Lex(text string) Lexed { return LexAppend(make([]Token, 0, len(text)/8+16), text) }

// LexAppend lexes text appending the tokens to buf[:0] (a buffer reused across files).
func LexAppend(buf []Token, text string) Lexed {
	lx := lexer{src: text, tokens: buf[:0]}
	lx.run()
	return Lexed{Tokens: lx.tokens, Errors: lx.errors}
}

type lexer struct {
	src    string
	pos    int
	tokens []Token
	errors []LexError
}

func isAlphabetic(r rune) bool {
	return unicode.IsLetter(r) || unicode.In(r, unicode.Nl, unicode.Other_Alphabetic)
}

func isAlphanumeric(r rune) bool { return isAlphabetic(r) || unicode.IsNumber(r) }

func isIdentStart(c rune) bool {
	return isAlphabetic(c) || c == '_' || c == '$' || (c >= 0x80 && isCurrencyOrConnector(c))
}

func isIdentPart(c rune) bool {
	return isAlphanumeric(c) || c == '_' || c == '$' ||
		(c >= 0x80 && (isCurrencyOrConnector(c) || isIdentifierIgnorable(c) || isCombiningMark(c)))
}

func isCurrencyOrConnector(c rune) bool {
	return c >= 0xa2 && c <= 0xa5 || c >= 0x20a0 && c <= 0x20cf || c == 0x203f || c == 0x2040 || c == 0x2054 ||
		c == 0xfe33 || c == 0xfe34 || c >= 0xfe4d && c <= 0xfe4f || c == 0xff3f || c == 0xff04
}

func isIdentifierIgnorable(c rune) bool {
	return c <= 0x8 || c >= 0xe && c <= 0x1b || c >= 0x7f && c <= 0x9f || c == 0xad || c >= 0x200b && c <= 0x200f ||
		c >= 0x202a && c <= 0x202e || c >= 0x2060 && c <= 0x2064 || c == 0xfeff
}

func isCombiningMark(c rune) bool {
	return c >= 0x300 && c <= 0x36f || c >= 0x483 && c <= 0x487 || c >= 0x591 && c <= 0x5bd || c >= 0x610 && c <= 0x61a ||
		c >= 0x64b && c <= 0x65f || c >= 0x900 && c <= 0x903 || c >= 0x93a && c <= 0x94f || c >= 0x1ab0 && c <= 0x1aff ||
		c >= 0x1dc0 && c <= 0x1dff || c >= 0x20d0 && c <= 0x20ff || c >= 0xfe20 && c <= 0xfe2f
}

func (lx *lexer) peek(off int) byte {
	if p := lx.pos + off; p < len(lx.src) {
		return lx.src[p]
	}
	return 0
}

func (lx *lexer) error(offset int, message string) {
	lx.errors = append(lx.errors, LexError{uint32(offset), message})
}

// char is the character at pos (U+0000 at the end); n its UTF-8 length (invalid bytes count
// as one character of length 1).
func (lx *lexer) char() (rune, int) {
	if lx.pos >= len(lx.src) {
		return 0, 0
	}
	return utf8.DecodeRuneInString(lx.src[lx.pos:])
}

func (lx *lexer) run() {
	deprecatedDoc := false
	for {
		triviaStart := lx.pos
	trivia:
		for {
			c := lx.peek(0)
			switch {
			case c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == 0x0c:
				lx.pos++
			case c == '/' && lx.peek(1) == '/':
				rest := lx.src[lx.pos:]
				end := strings.IndexByte(rest, '\n')
				if end < 0 {
					end = len(rest)
				}
				if cr := strings.IndexByte(rest[:end], '\r'); cr >= 0 {
					end = cr
				}
				lx.pos += end
			case c == '/' && lx.peek(1) == '*':
				start := lx.pos
				isDoc := lx.peek(2) == '*' && lx.peek(3) != '/'
				if end := strings.Index(lx.src[lx.pos+2:], "*/"); end >= 0 {
					lx.pos += 2 + end + 2
				} else {
					lx.pos = len(lx.src)
					lx.error(start, "unterminated comment")
				}
				if isDoc && containsFoldASCII(lx.src[start:lx.pos], "@deprecated") {
					deprecatedDoc = true
				}
			// Ctrl-Z at the end of input (JLS 3.5).
			case c == 0x1a && lx.pos+1 == len(lx.src):
				lx.pos++
			default:
				// Non-ASCII whitespace (NBSP and friends are not whitespace in Java).
				if c >= 0x80 {
					if r, n := lx.char(); unicode.Is(unicode.White_Space, r) && r != 0xa0 && r != 0x2007 && r != 0x202f {
						lx.pos += n
						continue
					}
				}
				break trivia
			}
		}
		if n := len(lx.tokens); n > 0 {
			lx.tokens[n-1].AdjacentToNext = triviaStart == lx.pos
		}
		start := lx.pos
		if start >= len(lx.src) {
			lx.tokens = append(lx.tokens, Token{Kind: TEof, Start: uint32(start), End: uint32(start), DeprecatedDoc: deprecatedDoc})
			return
		}
		kind, kw := lx.token()
		lx.tokens = append(lx.tokens, Token{Kind: kind, Keyword: kw, Start: uint32(start), End: uint32(lx.pos), DeprecatedDoc: deprecatedDoc})
		deprecatedDoc = false
	}
}

type opCand struct {
	text string
	kind TokenKind
}

func (lx *lexer) op(cands []opCand, fallback TokenKind) (TokenKind, Keyword) {
	for _, c := range cands {
		if strings.HasPrefix(lx.src[lx.pos:], c.text) {
			lx.pos += len(c.text)
			return c.kind, KwNone
		}
	}
	lx.pos++
	return fallback, KwNone
}

var (
	opsEq    = []opCand{{"==", TEqEq}}
	opsBang  = []opCand{{"!=", TBangEq}}
	opsLt    = []opCand{{"<<=", TAssignOp}, {"<<", TLtLt}, {"<=", TLtEq}}
	opsPlus  = []opCand{{"++", TPlusPlus}, {"+=", TAssignOp}}
	opsMinus = []opCand{{"->", TArrow}, {"--", TMinusMinus}, {"-=", TAssignOp}}
	opsStar  = []opCand{{"*=", TAssignOp}}
	opsSlash = []opCand{{"/=", TAssignOp}}
	opsPct   = []opCand{{"%=", TAssignOp}}
	opsCaret = []opCand{{"^=", TAssignOp}}
	opsAmp   = []opCand{{"&&", TAmpAmp}, {"&=", TAssignOp}}
	opsBar   = []opCand{{"||", TBarBar}, {"|=", TAssignOp}}
)

func (lx *lexer) token() (TokenKind, Keyword) {
	c := lx.peek(0)
	single := func(k TokenKind) (TokenKind, Keyword) {
		lx.pos++
		return k, KwNone
	}
	switch c {
	case '(':
		return single(TLParen)
	case ')':
		return single(TRParen)
	case '{':
		return single(TLBrace)
	case '}':
		return single(TRBrace)
	case '[':
		return single(TLBracket)
	case ']':
		return single(TRBracket)
	case ';':
		return single(TSemicolon)
	case ',':
		return single(TComma)
	case '@':
		return single(TAt)
	case '?':
		return single(TQuestion)
	case '~':
		return single(TTilde)
	case '>':
		return single(TGt)
	case '.':
		if isDigit(lx.peek(1)) {
			return lx.number()
		}
		if lx.peek(1) == '.' && lx.peek(2) == '.' {
			lx.pos += 3
			return TEllipsis, KwNone
		}
		return single(TDot)
	case ':':
		if lx.peek(1) == ':' {
			lx.pos += 2
			return TColonColon, KwNone
		}
		return single(TColon)
	case '=':
		return lx.op(opsEq, TEq)
	case '!':
		return lx.op(opsBang, TBang)
	case '<':
		return lx.op(opsLt, TLt)
	case '+':
		return lx.op(opsPlus, TPlus)
	case '-':
		return lx.op(opsMinus, TMinus)
	case '*':
		return lx.op(opsStar, TStar)
	case '/':
		return lx.op(opsSlash, TSlash)
	case '%':
		return lx.op(opsPct, TPercent)
	case '^':
		return lx.op(opsCaret, TCaret)
	case '&':
		return lx.op(opsAmp, TAmp)
	case '|':
		return lx.op(opsBar, TBar)
	case '\'':
		return lx.charLiteral()
	case '"':
		if lx.peek(1) == '"' && lx.peek(2) == '"' {
			return lx.textBlock()
		}
		return lx.stringLiteral()
	}
	if isDigit(c) {
		return lx.number()
	}
	ch, n := lx.char()
	if isIdentStart(ch) {
		start := lx.pos
		lx.pos += n
		for lx.pos < len(lx.src) {
			if b := lx.src[lx.pos]; b < 0x80 {
				if !asciiIdentPart[b] {
					break
				}
				lx.pos++
				continue
			}
			ch, n := lx.char()
			if !isIdentPart(ch) {
				break
			}
			lx.pos += n
		}
		if kw := keywordOf(lx.src[start:lx.pos]); kw != KwNone {
			return TKeyword, kw
		}
		return TIdentifier, KwNone
	}
	lx.error(lx.pos, "unexpected character")
	lx.pos += max(n, 1)
	return TUnknown, KwNone
}

func isDigit(c byte) bool    { return c >= '0' && c <= '9' }
func isHexDigit(c byte) bool { return isDigit(c) || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F' }

// number is JLS 3.10.1 / 3.10.2. The token kind decides the type; the value is computed later.
func (lx *lexer) number() (TokenKind, Keyword) {
	start := lx.pos
	digitOrUs := func(c byte, hex bool) bool { return isDigit(c) || c == '_' || (hex && isHexDigit(c)) }
	if lx.peek(0) == '0' && (lx.peek(1) == 'x' || lx.peek(1) == 'X') {
		lx.pos += 2
		for digitOrUs(lx.peek(0), true) {
			lx.pos++
		}
		isFloat := false
		if lx.peek(0) == '.' {
			isFloat = true
			lx.pos++
			for digitOrUs(lx.peek(0), true) {
				lx.pos++
			}
		}
		if lx.peek(0) == 'p' || lx.peek(0) == 'P' {
			isFloat = true
			lx.pos++
			if lx.peek(0) == '+' || lx.peek(0) == '-' {
				lx.pos++
			}
			for digitOrUs(lx.peek(0), false) {
				lx.pos++
			}
		}
		return lx.numberSuffix(start, isFloat)
	}
	if lx.peek(0) == '0' && (lx.peek(1) == 'b' || lx.peek(1) == 'B') {
		lx.pos += 2
		for digitOrUs(lx.peek(0), false) {
			lx.pos++
		}
		return lx.numberSuffix(start, false)
	}
	isFloat := false
	for digitOrUs(lx.peek(0), false) {
		lx.pos++
	}
	if lx.peek(0) == '.' && lx.peek(1) != '.' {
		isFloat = true
		lx.pos++
		for digitOrUs(lx.peek(0), false) {
			lx.pos++
		}
	}
	if lx.peek(0) == 'e' || lx.peek(0) == 'E' {
		save := lx.pos
		lx.pos++
		if lx.peek(0) == '+' || lx.peek(0) == '-' {
			lx.pos++
		}
		if isDigit(lx.peek(0)) {
			isFloat = true
			for digitOrUs(lx.peek(0), false) {
				lx.pos++
			}
		} else {
			lx.pos = save
		}
	}
	return lx.numberSuffix(start, isFloat)
}

func (lx *lexer) numberSuffix(start int, isFloat bool) (TokenKind, Keyword) {
	var kind TokenKind
	switch c := lx.peek(0); {
	case (c == 'l' || c == 'L') && !isFloat:
		lx.pos++
		kind = TLongLiteral
	case c == 'f' || c == 'F':
		lx.pos++
		kind = TFloatLiteral
	case c == 'd' || c == 'D':
		lx.pos++
		kind = TDoubleLiteral
	case isFloat:
		kind = TDoubleLiteral
	default:
		kind = TIntLiteral
	}
	// Glued identifier characters make the literal malformed (`123abc`); consume them so the
	// parser sees one bad token rather than two.
	glued := false
	for lx.pos < len(lx.src) {
		ch, n := lx.char()
		if !(isAlphanumeric(ch) || ch == '_') {
			break
		}
		glued = true
		lx.pos += n
	}
	if glued {
		lx.error(start, "malformed number literal")
	}
	return kind, KwNone
}

func (lx *lexer) quoted(kind TokenKind, quote byte, what string) (TokenKind, Keyword) {
	start := lx.pos
	lx.pos++
	for lx.pos < len(lx.src) {
		switch lx.src[lx.pos] {
		case '\\':
			lx.pos += 2
		case quote:
			lx.pos++
			return kind, KwNone
		case '\n', '\r':
			goto unterminated
		default:
			lx.pos++
		}
	}
unterminated:
	lx.pos = min(lx.pos, len(lx.src))
	lx.error(start, "unterminated "+what)
	return kind, KwNone
}

func (lx *lexer) charLiteral() (TokenKind, Keyword) {
	return lx.quoted(TCharLiteral, '\'', "character literal")
}

func (lx *lexer) stringLiteral() (TokenKind, Keyword) {
	return lx.quoted(TStringLiteral, '"', "string literal")
}

func (lx *lexer) textBlock() (TokenKind, Keyword) {
	start := lx.pos
	lx.pos += 3
	for lx.pos < len(lx.src) {
		switch {
		case lx.src[lx.pos] == '\\':
			lx.pos += 2
		case lx.src[lx.pos] == '"' && lx.peek(1) == '"' && lx.peek(2) == '"':
			lx.pos += 3
			return TTextBlock, KwNone
		default:
			lx.pos++
		}
	}
	lx.pos = min(lx.pos, len(lx.src))
	lx.error(start, "unterminated text block")
	return TTextBlock, KwNone
}

// asciiIdentPart: the ASCII characters that continue an identifier (letters, digits, `_`,
// `$`, and the identifier-ignorable control characters).
var asciiIdentPart = func() (t [128]bool) {
	for c := range 128 {
		t[c] = isIdentPart(rune(c))
	}
	return
}()

// keywordOf is the keyword spelled s (KwNone: an identifier).
func keywordOf(s string) Keyword {
	if len(s) < 1 || len(s) > 12 || s[0] < '_' || s[0] > 'w' {
		return KwNone
	}
	return keywords[s]
}

// containsFoldASCII: needle (lower-case ASCII, starting with a non-letter) occurs in haystack
// ignoring ASCII case.
func containsFoldASCII(haystack, needle string) bool {
outer:
	for i := 0; i+len(needle) <= len(haystack); i++ {
		at := strings.IndexByte(haystack[i:], needle[0])
		if at < 0 || i+at+len(needle) > len(haystack) {
			return false
		}
		i += at
		for j := 1; j < len(needle); j++ {
			c := haystack[i+j]
			if c >= 'A' && c <= 'Z' {
				c += 'a' - 'A'
			}
			if c != needle[j] {
				continue outer
			}
		}
		return true
	}
	return false
}
