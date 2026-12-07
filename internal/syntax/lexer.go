package syntax

// Kotlin lexer: port of crates/kestrel_syntax/src/lexer.rs, itself a hand-written port of
// `compiler/psi/parser/src/org/jetbrains/kotlin/lexer/Kotlin.flex` from the Kotlin project
// (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
// License 2.0). Modified: translated from JFlex to Rust, then to Go.
//
// The token stream is identical to the Rust lexer's (checked by internal/oracle), including
// zero-length DANGLING_NEWLINE tokens; carriage returns are white space.
//
// Allocation: the token arrays are the only allocations. Lexer.Tokenize reuses them across
// calls, so a lexer kept per worker lexes with zero allocations in steady state.

import (
	"errors"
	"fmt"
	"unicode"
	"unicode/utf8"
)

// MaxSourceLen is the largest source the lexer and parser accept: token offsets are uint32, and
// with at most 1.5 tokens per byte (a quote, a dangling newline and the newline) plus the
// productions of the parser, token and node indices stay below 2^32 too.
const MaxSourceLen = 1<<31 - 1

// ErrSourceTooLarge is returned for sources longer than MaxSourceLen.
var ErrSourceTooLarge = errors.New("source too large")

func checkSourceLen(src []byte) error {
	if len(src) > MaxSourceLen {
		return fmt.Errorf("%w: %d bytes (at most %d)", ErrSourceTooLarge, len(src), MaxSourceLen)
	}
	return nil
}

// Tokens holds a lexed file as parallel arrays plus a sentinel end offset:
// Starts[i] is the start of token i, Starts[len(Kinds)] is the text length.
type Tokens struct {
	Kinds  []Kind
	Starts []uint32
}

func (t *Tokens) Len() int { return len(t.Kinds) }

// Range is the byte range of token i.
func (t *Tokens) Range(i int) (uint32, uint32) { return t.Starts[i], t.Starts[i+1] }

type lexState uint8

const (
	stInitial lexState = iota
	stStringPrefix
	stString
	stRawString
	stShortTemplateEntry
	stLongTemplateEntry
	stUnmatchedBacktick
)

type savedState struct {
	state          lexState
	lbraceCount    uint32
	requiredPrefix int32
}

// Lexer is reusable: the token buffers and state stack survive between Tokenize calls.
type Lexer struct {
	src            []byte
	pos            int
	state          lexState
	stack          []savedState
	lbraceCount    uint32
	requiredPrefix int32
	out            Tokens
	// dollarRunEnd is the end of the last `$` run measured in lexMain: inside a run that is not
	// followed by a quote, each `$` is one token, and re-measuring the rest of the run for every
	// one of them would make `$$$...$` quadratic.
	dollarRunEnd int
}

// Tokenize lexes src into a fresh Tokens value.
func Tokenize(src []byte) (Tokens, error) {
	if err := checkSourceLen(src); err != nil {
		return Tokens{}, err
	}
	var lx Lexer
	lx.out.Kinds = make([]Kind, 0, len(src)/3)
	lx.out.Starts = make([]uint32, 0, len(src)/3+1)
	return lx.Tokenize(src)
}

// Tokenize lexes src, reusing the buffers of the previous call. The returned Tokens alias the
// lexer's buffers: they are valid until the next call, and one Lexer must not be used by two
// goroutines at once.
func (lx *Lexer) Tokenize(src []byte) (Tokens, error) {
	if err := checkSourceLen(src); err != nil {
		return Tokens{}, err
	}
	lx.src = src
	lx.dollarRunEnd = 0
	lx.pos = 0
	lx.state = stInitial
	lx.stack = lx.stack[:0]
	lx.lbraceCount = 0
	lx.requiredPrefix = -1
	lx.out.Kinds = lx.out.Kinds[:0]
	lx.out.Starts = lx.out.Starts[:0]
	for lx.pos < len(lx.src) {
		switch lx.state {
		case stInitial, stLongTemplateEntry, stUnmatchedBacktick:
			lx.lexMain()
		case stStringPrefix:
			lx.lexStringPrefix()
		case stString, stRawString:
			lx.lexString()
		case stShortTemplateEntry:
			lx.lexShortTemplate()
		}
	}
	lx.out.Starts = append(lx.out.Starts, uint32(len(src)))
	lx.src = nil
	return lx.out, nil
}

// asciiClass: bit 0 letter (`_` or alphabetic), bit 1 identifier part.
var asciiClass = func() (t [128]uint8) {
	for c := 0; c < 128; c++ {
		switch {
		case c == '_' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z':
			t[c] = 3
		case c >= '0' && c <= '9':
			t[c] = 2
		}
	}
	return t
}()

// Rust `char::is_alphabetic`: the Unicode Alphabetic property.
func isAlphabetic(r rune) bool {
	return unicode.IsLetter(r) || unicode.Is(unicode.Nl, r) || unicode.Is(unicode.Other_Alphabetic, r)
}

func isLetter(r rune) bool {
	if r < utf8.RuneSelf {
		return asciiClass[r]&1 != 0
	}
	return isAlphabetic(r)
}

// Rust `char::is_alphanumeric`: Alphabetic or Numeric (Nd, Nl, No).
func isIdentPart(r rune) bool {
	if r < utf8.RuneSelf {
		return asciiClass[r]&2 != 0
	}
	return isAlphabetic(r) || unicode.IsNumber(r)
}

func isDigit(b byte) bool { return b >= '0' && b <= '9' }

func isHex(b byte) bool { return isDigit(b) || b >= 'a' && b <= 'f' || b >= 'A' && b <= 'F' }

func hardKeyword(s []byte) (Kind, bool) {
	switch string(s) { // no allocation: the compiler switches on the bytes
	case "typealias":
		return TYPE_ALIAS_KEYWORD, true
	case "interface":
		return INTERFACE_KEYWORD, true
	case "continue":
		return CONTINUE_KEYWORD, true
	case "package":
		return PACKAGE_KEYWORD, true
	case "return":
		return RETURN_KEYWORD, true
	case "object":
		return OBJECT_KEYWORD, true
	case "while":
		return WHILE_KEYWORD, true
	case "break":
		return BREAK_KEYWORD, true
	case "class":
		return CLASS_KEYWORD, true
	case "throw":
		return THROW_KEYWORD, true
	case "false":
		return FALSE_KEYWORD, true
	case "super":
		return SUPER_KEYWORD, true
	case "typeof":
		return TYPEOF_KEYWORD, true
	case "when":
		return WHEN_KEYWORD, true
	case "true":
		return TRUE_KEYWORD, true
	case "this":
		return THIS_KEYWORD, true
	case "null":
		return NULL_KEYWORD, true
	case "else":
		return ELSE_KEYWORD, true
	case "try":
		return TRY_KEYWORD, true
	case "val":
		return VAL_KEYWORD, true
	case "var":
		return VAR_KEYWORD, true
	case "fun":
		return FUN_KEYWORD, true
	case "for":
		return FOR_KEYWORD, true
	case "is":
		return IS_KEYWORD, true
	case "in":
		return IN_KEYWORD, true
	case "if":
		return IF_KEYWORD, true
	case "do":
		return DO_KEYWORD, true
	case "as":
		return AS_KEYWORD, true
	}
	return 0, false
}

func (lx *Lexer) peek(off int) byte {
	if p := lx.pos + off; p < len(lx.src) {
		return lx.src[p]
	}
	return 0
}

// charAt decodes the character at pos; size 0 at the end of input.
func (lx *Lexer) charAt(pos int) (rune, int) {
	if pos >= len(lx.src) {
		return 0, 0
	}
	if b := lx.src[pos]; b < utf8.RuneSelf {
		return rune(b), 1
	}
	return utf8.DecodeRune(lx.src[pos:])
}

func (lx *Lexer) emit(kind Kind, start int) {
	lx.out.Kinds = append(lx.out.Kinds, kind)
	lx.out.Starts = append(lx.out.Starts, uint32(start))
}

func (lx *Lexer) pushState(st lexState) {
	lx.stack = append(lx.stack, savedState{lx.state, lx.lbraceCount, lx.requiredPrefix})
	lx.lbraceCount = 0
	lx.requiredPrefix = -1
	lx.state = st
}

func (lx *Lexer) pushInterpolationPrefix(prefix int32) {
	lx.stack = append(lx.stack, savedState{lx.state, lx.lbraceCount, lx.requiredPrefix})
	lx.lbraceCount = 0
	lx.requiredPrefix = prefix
	lx.state = stStringPrefix
}

func (lx *Lexer) popState() {
	n := len(lx.stack)
	if n == 0 {
		// JFlex throws here; the rules below never pop more than they pushed.
		panic("lexer state stack underflow")
	}
	s := lx.stack[n-1]
	lx.stack = lx.stack[:n-1]
	lx.lbraceCount = s.lbraceCount
	lx.requiredPrefix = s.requiredPrefix
	lx.state = s.state
}

// identLenAt is the length of a (plain or backquoted) identifier at pos, or 0.
func (lx *Lexer) identLenAt(pos int) int {
	c, size := lx.charAt(pos)
	if size == 0 {
		return 0
	}
	if c == '`' {
		for p := pos + 1; p < len(lx.src); p++ {
			switch lx.src[p] {
			case '`':
				if p > pos+1 {
					return p + 1 - pos
				}
				return 0
			case '\n':
				return 0
			}
		}
		return 0
	}
	if !isLetter(c) {
		return 0
	}
	p := pos + size
	for p < len(lx.src) {
		if b := lx.src[p]; b < utf8.RuneSelf {
			if asciiClass[b]&2 == 0 {
				break
			}
			p++
			continue
		}
		c, size := utf8.DecodeRune(lx.src[p:])
		if !isIdentPart(c) {
			break
		}
		p += size
	}
	return p - pos
}

func (lx *Lexer) lexStringPrefix() {
	start := lx.pos
	switch {
	case lx.peek(0) == '"' && lx.peek(1) == '"' && lx.peek(2) == '"':
		lx.pos += 3
		lx.state = stRawString
	case lx.peek(0) == '"':
		lx.pos++
		lx.state = stString
	default:
		// Unreachable for any input: STRING_PREFIX is only entered before a quote.
		lx.badCharExclusive()
		return
	}
	lx.emit(OPEN_QUOTE, start)
}

// badCharExclusive is the `<exclusive> .` fallback.
func (lx *Lexer) badCharExclusive() {
	start := lx.pos
	_, size := lx.charAt(lx.pos)
	lx.pos += size
	lx.emit(BAD_CHARACTER, start)
}

func (lx *Lexer) lexString() {
	start := lx.pos
	raw := lx.state == stRawString
	switch b := lx.peek(0); {
	case b == '\n' && raw:
		lx.pos++
		lx.emit(REGULAR_STRING_PART, start)
	case b == '\n':
		// popState(); yypushback(1): a zero-length token.
		lx.popState()
		lx.emit(DANGLING_NEWLINE, start)
	case b == '"' && raw:
		n := 0
		for lx.peek(n) == '"' {
			n++
		}
		switch {
		case n == 3:
			lx.pos += 3
			lx.popState()
			lx.emit(CLOSING_QUOTE, start)
		case n > 3:
			lx.pos += n - 3
			lx.emit(REGULAR_STRING_PART, start)
		default:
			lx.pos++
			lx.emit(REGULAR_STRING_PART, start)
		}
	case b == '"':
		lx.pos++
		lx.popState()
		lx.emit(CLOSING_QUOTE, start)
	case b == '\\' && raw:
		lx.pos++
		lx.emit(REGULAR_STRING_PART, start)
	case b == '\\':
		if n := lx.escapeLen(lx.pos); n == 0 {
			lx.badCharExclusive()
		} else {
			lx.pos += n
			lx.emit(ESCAPE_SEQUENCE, start)
		}
	case b == '$':
		lx.lexDollarInString()
	default:
		p := lx.pos
		for p < len(lx.src) {
			c := lx.src[p]
			if c == '\\' || c == '"' || c == '\n' || c == '$' {
				break
			}
			p++
		}
		lx.pos = p
		lx.emit(REGULAR_STRING_PART, start)
	}
}

// escapeLen is the length of the ESCAPE_SEQUENCE at pos (a backslash), or 0.
func (lx *Lexer) escapeLen(pos int) int {
	s := lx.src[pos:]
	if len(s) >= 6 && s[1] == 'u' && isHex(s[2]) && isHex(s[3]) && isHex(s[4]) && isHex(s[5]) {
		return 6
	}
	c, size := lx.charAt(pos + 1)
	if size == 0 || c == '\n' {
		return 0
	}
	return 1 + size
}

func (lx *Lexer) lexDollarInString() {
	start := lx.pos
	d := 0
	for lx.peek(d) == '$' {
		d++
	}
	ident := lx.identLenAt(lx.pos + d)
	lbrace := lx.peek(d) == '{'
	p := lx.requiredPrefix
	di := int32(d)
	switch {
	case ident > 0: // SHORT_TEMPLATE_ENTRY
		switch {
		case di == p:
			lx.pos += d
			lx.pushState(stShortTemplateEntry)
			lx.emit(SHORT_TEMPLATE_ENTRY_START, start)
		case di < p:
			lx.pos += d
			lx.emit(REGULAR_STRING_PART, start)
		default:
			lx.pos += int(di - p)
			lx.emit(REGULAR_STRING_PART, start)
		}
	case lbrace: // LONG_TEMPLATE_ENTRY_START
		switch {
		case di == p:
			lx.pos += d + 1
			lx.pushState(stLongTemplateEntry)
			lx.emit(LONG_TEMPLATE_ENTRY_START, start)
		case di < p:
			lx.pos += d
			lx.emit(REGULAR_STRING_PART, start)
		default:
			lx.pos += int(di - p)
			lx.emit(REGULAR_STRING_PART, start)
		}
	default: // LONELY_DOLLAR
		lx.pos += d
		lx.emit(REGULAR_STRING_PART, start)
	}
}

func (lx *Lexer) lexShortTemplate() {
	start := lx.pos
	if n := lx.identLenAt(lx.pos); n > 0 {
		kind := IDENTIFIER
		if string(lx.src[lx.pos:lx.pos+n]) == "this" {
			kind = THIS_KEYWORD
		}
		lx.pos += n
		lx.popState()
		lx.emit(kind, start)
		return
	}
	// JFlex would error on '\n' (`.` excludes it); a bad character keeps the lexer total.
	lx.badCharExclusive()
}

// lexBlockComment lexes a nested block or doc comment starting at lx.pos (`/*`).
func (lx *Lexer) lexBlockComment(kind Kind, openLen int) {
	start := lx.pos
	lx.pos += openLen
	depth := 0
	for lx.pos < len(lx.src) {
		b := lx.src[lx.pos]
		switch {
		case b == '/' && lx.peek(1) == '*':
			depth++
			lx.pos += 2
		case b == '*' && lx.peek(1) == '/':
			lx.pos += 2
			if depth == 0 {
				lx.emit(kind, start)
				return
			}
			depth--
		default:
			lx.pos++
		}
	}
	lx.emit(kind, start)
}

// lexNumber: the longest match of INTEGER_LITERAL (with the `..` lookahead rule) and
// DOUBLE_LITERAL.
func (lx *Lexer) lexNumber() Kind {
	s := lx.src
	n := len(s)
	start := lx.pos
	digits := func(p int) int { // DIGITS = [0-9][_0-9]*
		if p < n && isDigit(s[p]) {
			p++
			for p < n && (isDigit(s[p]) || s[p] == '_') {
				p++
			}
		}
		return p
	}
	intSuffix := func(p int) int {
		if p < n && (s[p] == 'u' || s[p] == 'U') {
			p++
		}
		if p < n && (s[p] == 'l' || s[p] == 'L') {
			p++
		}
		return p
	}
	exponent := func(p int) (int, bool) {
		if p < n && (s[p] == 'e' || s[p] == 'E') {
			q := p + 1
			if q < n && (s[q] == '+' || s[q] == '-') {
				q++
			}
			for q < n && (isDigit(s[q]) || s[q] == '_') {
				q++
			}
			return q, true
		}
		return 0, false
	}
	fSuffix := func(p int) int {
		if p < n && (s[p] == 'f' || s[p] == 'F') {
			return p + 1
		}
		return p
	}

	intEnd := 0
	if isDigit(s[start]) {
		if s[start] == '0' && start+1 < n && (s[start+1] == 'x' || s[start+1] == 'X') {
			p := start + 2
			for p < n && (isHex(s[p]) || s[p] == '_') {
				p++
			}
			intEnd = intSuffix(p)
		} else if s[start] == '0' && start+1 < n && (s[start+1] == 'b' || s[start+1] == 'B') {
			p := start + 2
			for p < n && (isDigit(s[p]) || s[p] == '_') {
				p++
			}
			intEnd = intSuffix(p)
		}
		intEnd = max(intEnd, intSuffix(digits(start)))
	}

	dblEnd := 0
	p := digits(start)
	// DIGITS? "." DIGITS EXPONENT? [Ff]?
	if p < n && s[p] == '.' && p+1 < n && isDigit(s[p+1]) {
		q := digits(p + 1)
		if e, ok := exponent(q); ok {
			q = e
		}
		dblEnd = fSuffix(q)
	}
	// DIGITS (EXPONENT [Ff]? | [Ff])
	if p > start {
		if q, ok := exponent(p); ok {
			dblEnd = max(dblEnd, fSuffix(q))
		} else if p < n && (s[p] == 'f' || s[p] == 'F') {
			dblEnd = max(dblEnd, p+1)
		}
	}
	// `{INTEGER_LITERAL}\.\.` has length intEnd+2 and wins over a double of the same or shorter
	// length; it yields INTEGER_LITERAL of length intEnd.
	intRange := intEnd > 0 && intEnd+1 < n && s[intEnd] == '.' && s[intEnd+1] == '.'
	if dblEnd > intEnd && !(intRange && intEnd+2 >= dblEnd) {
		lx.pos = dblEnd
		return FLOAT_LITERAL
	}
	lx.pos = intEnd
	return INTEGER_LITERAL
}

func (lx *Lexer) lexCharLiteral() {
	s := lx.src
	p := lx.pos + 1
loop:
	for p < len(s) {
		switch s[p] {
		case '\'':
			p++
			break loop
		case '\n':
			break loop
		case '\\':
			n := lx.escapeLen(p)
			if n == 0 { // the trailing `\` alternative
				p++
				break loop
			}
			p += n
		default:
			_, size := lx.charAt(p)
			p += size
		}
	}
	lx.pos = p
}

func isSpace(b byte) bool { return b == ' ' || b == '\n' || b == '\t' || b == '\f' || b == '\r' }

// Byte classes of the first byte of a token in lexMain, so that it dispatches through a jump
// table instead of a chain of comparisons.
const (
	clBad uint8 = iota // other ASCII: BAD_CHARACTER
	clSpace
	clQuote
	clDollar
	clSlash
	clHash
	clDigit
	clDot
	clApos
	clBacktick
	clLBrace
	clRBrace
	clExcl
	clIdent // ASCII letter or `_`
	clOperator
	clNonASCII
)

var byteClass = func() (t [256]uint8) {
	for c := 0x80; c < 256; c++ {
		t[c] = clNonASCII
	}
	for c := 0; c < 128; c++ {
		if asciiClass[c]&1 != 0 {
			t[c] = clIdent
		}
	}
	for _, c := range []byte(" \n\t\f\r") {
		t[c] = clSpace
	}
	for c := '0'; c <= '9'; c++ {
		t[c] = clDigit
	}
	for _, c := range []byte("=+-*%<>&|:;[]()?,@") {
		t[c] = clOperator
	}
	t['"'], t['$'], t['/'], t['#'], t['.'], t['\''], t['`'] = clQuote, clDollar, clSlash, clHash, clDot, clApos, clBacktick
	t['{'], t['}'], t['!'] = clLBrace, clRBrace, clExcl
	return t
}()

// identCont: 1 for an ASCII identifier part, 2 for a non-ASCII byte (decode and ask Unicode).
var identCont = func() (t [256]uint8) {
	for c := 0; c < 256; c++ {
		switch {
		case c >= utf8.RuneSelf:
			t[c] = 2
		case asciiClass[c]&2 != 0:
			t[c] = 1
		}
	}
	return t
}()

// keywordShape has bit len set at [first letter] when a hard keyword of that length starts with
// that letter: most identifiers are rejected without comparing text.
var keywordShape = func() (t [26]uint16) {
	for _, k := range []string{"typealias", "interface", "continue", "package", "return", "object", "while", "break",
		"class", "throw", "false", "super", "typeof", "when", "true", "this", "null", "else", "try", "val", "var",
		"fun", "for", "is", "in", "if", "do", "as"} {
		t[k[0]-'a'] |= 1 << len(k)
	}
	return t
}()

func (lx *Lexer) lexMain() {
	start := lx.pos
	s := lx.src
	b := s[start]
	var kind Kind
	switch byteClass[b] {
	case clIdent:
		if b == 'a' && lx.peek(1) == 's' && lx.peek(2) == '?' {
			lx.pos += 3
			kind = AS_SAFE
			break
		}
		p := start + 1
		for p < len(s) && identCont[s[p]] == 1 {
			p++
		}
		if p < len(s) && identCont[s[p]] == 2 {
			p = start + lx.identLenAt(start)
		}
		lx.pos = p
		kind = IDENTIFIER
		if n := p - start; b >= 'a' && b <= 'z' && n < 16 && keywordShape[b-'a']&(1<<n) != 0 {
			if k, ok := hardKeyword(s[start:p]); ok {
				kind = k
			}
		}
	case clSpace:
		p := start + 1
		for p < len(s) && byteClass[s[p]] == clSpace {
			p++
		}
		lx.pos = p
		kind = WHITE_SPACE
	case clOperator:
		kind, _ = lx.operator(b)
	case clLBrace:
		if lx.state == stLongTemplateEntry {
			lx.lbraceCount++
		}
		lx.pos++
		kind = LBRACE
	case clRBrace:
		lx.pos++
		kind = RBRACE
		if lx.state == stLongTemplateEntry {
			if lx.lbraceCount == 0 {
				lx.popState()
				kind = LONG_TEMPLATE_ENTRY_END
			} else {
				lx.lbraceCount--
			}
		}
	case clDot:
		switch {
		case isDigit(lx.peek(1)):
			kind = lx.lexNumber()
		case lx.peek(1) == '.' && lx.peek(2) == '.':
			lx.pos += 3
			kind = RESERVED
		case lx.peek(1) == '.' && lx.peek(2) == '<':
			lx.pos += 3
			kind = RANGE_UNTIL
		case lx.peek(1) == '.':
			lx.pos += 2
			kind = RANGE
		default:
			lx.pos++
			kind = DOT
		}
	case clQuote:
		lx.pushInterpolationPrefix(1)
		return // no token: continue in STRING_PREFIX
	case clDollar:
		if start >= lx.dollarRunEnd {
			e := start + 1
			for e < len(s) && s[e] == '$' {
				e++
			}
			lx.dollarRunEnd = e
		}
		d := lx.dollarRunEnd - start
		if lx.peek(d) == '"' {
			lx.pos += d
			lx.pushInterpolationPrefix(int32(d))
			kind = INTERPOLATION_PREFIX
		} else if n := lx.identLenAt(start + 1); n > 0 {
			lx.pos = start + 1 + n
			kind = FIELD_IDENTIFIER
		} else {
			lx.pos++
			kind = BAD_CHARACTER
		}
	case clSlash:
		switch lx.peek(1) {
		case '/':
			lx.pos = lineEnd(s, start+2)
			kind = EOL_COMMENT
		case '*':
			if lx.peek(2) == '*' && lx.peek(3) == '/' {
				lx.pos += 4
				kind = BLOCK_COMMENT
			} else if lx.peek(2) == '*' {
				lx.lexBlockComment(DOC_COMMENT, 3)
				return
			} else {
				lx.lexBlockComment(BLOCK_COMMENT, 2)
				return
			}
		case '=':
			lx.pos += 2
			kind = DIVEQ
		default:
			lx.pos++
			kind = DIV
		}
	case clHash:
		if lx.peek(1) == '!' && start == 0 {
			lx.pos = lineEnd(s, start+2)
			kind = SHEBANG_COMMENT
		} else {
			lx.pos++
			kind = HASH
		}
	case clDigit:
		kind = lx.lexNumber()
	case clApos:
		lx.lexCharLiteral()
		kind = CHARACTER_LITERAL
	case clBacktick:
		if n := lx.identLenAt(start); n > 0 {
			lx.pos += n
			kind = IDENTIFIER
		} else {
			lx.pos++
			lx.pushState(stUnmatchedBacktick)
			kind = BAD_CHARACTER
		}
	case clExcl:
		n1, n2 := lx.peek(1), lx.peek(2)
		switch {
		case n1 == 'i' && (n2 == 'n' || n2 == 's'):
			if c, size := lx.charAt(start + 3); size > 0 && isIdentPart(c) {
				lx.pos++
				kind = EXCL
			} else {
				lx.pos += 3
				kind = NOT_IS
				if n2 == 'n' {
					kind = NOT_IN
				}
			}
		case n1 == '=' && n2 == '=':
			lx.pos += 3
			kind = EXCLEQEQEQ
		case n1 == '=':
			lx.pos += 2
			kind = EXCLEQ
		default:
			lx.pos++
			kind = EXCL
		}
	case clNonASCII:
		if n := lx.identLenAt(start); n > 0 {
			lx.pos += n
			kind = IDENTIFIER
		} else {
			_, size := lx.charAt(start)
			lx.pos += size
			kind = BAD_CHARACTER
		}
	default: // clBad
		lx.pos++
		kind = BAD_CHARACTER
	}
	lx.emit(kind, start)
}

func lineEnd(s []byte, p int) int {
	for p < len(s) && s[p] != '\n' {
		p++
	}
	return p
}

func (lx *Lexer) operator(b byte) (Kind, bool) {
	n1, n2 := lx.peek(1), lx.peek(2)
	var kind Kind
	length := 1
	switch b {
	case '=':
		switch {
		case n1 == '=' && n2 == '=':
			kind, length = EQEQEQ, 3
		case n1 == '=':
			kind, length = EQEQ, 2
		case n1 == '>':
			kind, length = DOUBLE_ARROW, 2
		default:
			kind = EQ
		}
	case '+':
		switch n1 {
		case '+':
			kind, length = PLUSPLUS, 2
		case '=':
			kind, length = PLUSEQ, 2
		default:
			kind = PLUS
		}
	case '-':
		switch n1 {
		case '-':
			kind, length = MINUSMINUS, 2
		case '=':
			kind, length = MINUSEQ, 2
		case '>':
			kind, length = ARROW, 2
		default:
			kind = MINUS
		}
	case '*':
		kind = pick2(n1 == '=', MULTEQ, MUL, &length)
	case '%':
		kind = pick2(n1 == '=', PERCEQ, PERC, &length)
	case '<':
		kind = pick2(n1 == '=', LTEQ, LT, &length)
	case '>':
		kind = pick2(n1 == '=', GTEQ, GT, &length)
	case '&':
		kind = pick2(n1 == '&', ANDAND, AND, &length)
	case '|':
		kind = pick2(n1 == '|', OROR, OR, &length)
	case ':':
		kind = pick2(n1 == ':', COLONCOLON, COLON, &length)
	case ';':
		kind = pick2(n1 == ';', DOUBLE_SEMICOLON, SEMICOLON, &length)
	case '[':
		kind = LBRACKET
	case ']':
		kind = RBRACKET
	case '{':
		kind = LBRACE
	case '}':
		kind = RBRACE
	case '(':
		kind = LPAR
	case ')':
		kind = RPAR
	case '?':
		kind = QUEST
	case ',':
		kind = COMMA
	case '@':
		kind = AT
	default:
		return 0, false
	}
	lx.pos += length
	return kind, true
}

func pick2(two bool, k2, k1 Kind, length *int) Kind {
	if two {
		*length = 2
		return k2
	}
	return k1
}
