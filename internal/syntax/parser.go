package syntax

import (
	"errors"
	"strings"
)

// Port of crates/kestrel_syntax/src/parsing (itself a port of the Kotlin compiler parser,
// `KotlinParsing.java` / `KotlinExpressionParsing.java` and helpers in
// compiler/psi/parser/src/org/jetbrains/kotlin/parsing/, Copyright 2010-2026 JetBrains s.r.o.
// and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
// Rust, then to Go. Function names follow the Rust port (in camelCase) so both can be read side
// by side.
//
// IntelliJ parses BLOCKs and LAMBDA_EXPRESSIONs lazily: the file-level parse collapses them
// (advanceBalancedBlock) and their contents are reparsed later from the element text with a
// fresh builder. We parse eagerly but emulate that reparse (reparseLazily).

// Entry selects the grammar root.
type Entry uint8

const (
	EntryFile Entry = iota
	EntryScript
)

// EntryFor is the entry of a file by its name: .kts files are scripts, everything else a file.
func EntryFor(path string) Entry {
	if strings.HasSuffix(path, ".kts") {
		return EntryScript
	}
	return EntryFile
}

// Parser is reusable: its lexer and builder keep their buffers between files. One Parser must
// not be used by two goroutines at once (keep one per worker).
type Parser struct {
	lx Lexer
	b  Builder
	// depth counts the active guarded recursion levels (see enterNesting).
	depth int
	// RustOracleCompat reproduces the known deviations of the Rust kestrel from kotlinc (listed
	// in docs/GO_REWRITE.md, "Compatibility baseline") so that the differential tests can
	// compare everything else byte for byte. Only those tests set it; kotlinc's behavior is the
	// default.
	RustOracleCompat bool
	// byClause >= 0 while parsing through a KotlinParsing created by createForByClause:
	// SemanticWhitespaceAwarePsiBuilderForByClause.getStackSize() is newlinesStackLen() - byClause.
	byClause int
}

// ParseFile parses a .kt file into a new tree.
func ParseFile(src []byte) (*Tree, error) { return parseNew(src, EntryFile) }

// ParseScript parses a .kts file into a new tree.
func ParseScript(src []byte) (*Tree, error) { return parseNew(src, EntryScript) }

func parseNew(src []byte, entry Entry) (*Tree, error) {
	var p Parser
	t := new(Tree)
	if err := p.ParseInto(t, src, entry); err != nil {
		return nil, err
	}
	return t, nil
}

// MaxNesting bounds the guarded recursion levels (expressions, types, statement lists, member
// declarations, annotated block-level expressions). The Rust kestrel parses on 64 MiB stacks,
// which hold about 32,000 such levels (docs of parsing::parse); Go stacks grow to 1 GiB, and
// TestNestingLimit checks that the deepest shapes at this limit fit.
const MaxNesting = 50_000

// ErrNestingTooDeep is returned when the input nests deeper than MaxNesting.
var ErrNestingTooDeep = errors.New("syntax nested too deeply")

// errArenaFull is panicked by the builder when a production or marker index would not fit in
// uint32; ParseInto turns it into an error.
var errArenaFull = errors.New("parser arena exceeds 2^32 entries")

// ParseInto parses src into t, reusing the buffers of the parser and of t. t references src and
// is overwritten: a Tree must not be reused while it is still read. On error t is left empty.
func (p *Parser) ParseInto(t *Tree, src []byte, entry Entry) (err error) {
	tokens, err := p.lx.Tokenize(src)
	if err != nil {
		return err
	}
	defer func() {
		if r := recover(); r != nil {
			e, ok := r.(error)
			if !ok || (e != ErrNestingTooDeep && e != errArenaFull) {
				panic(r)
			}
			p.depth = 0
			t.reset(nil, 0)
			t.finish(0)
			err = e
		}
	}()
	p.b.reset(src, tokens)
	p.byClause = -1
	p.depth = 0
	if entry == EntryFile {
		p.parseFile()
	} else {
		p.parseScript()
	}
	p.b.finish(t)
	return nil
}

// enterNesting and leaveNesting bracket every guarded recursive call. On the panic path the
// counter is reset by ParseInto.
func (p *Parser) enterNesting() {
	p.depth++
	if p.depth > MaxNesting {
		panic(ErrNestingTooDeep)
	}
}

func (p *Parser) leaveNesting() { p.depth-- }

// reparseLazily emulates marker.collapse(...) of a lazily parsed element followed by IntelliJ's
// reparse of that element: m must have been opened at the element's `{` and the builder must be
// just past the element (after advanceBalancedBlock). The element is rolled back and reparsed by
// reparse as if it were a separate file.
func (p *Parser) reparseLazily(m Marker, reparse func(*Parser)) {
	end := p.b.lastConsumedEnd()
	p.b.rollbackTo(m)
	// The reparse uses KotlinParsing.createForTopLevel.
	byClause := p.byClause
	p.byClause = -1
	p.b.enterLazy(end)
	reparse(p)
	p.b.exitLazy()
	p.byClause = byClause
}

// withByClause is createForByClause(myBuilder, isLazy): runs f with a by-clause parser.
func (p *Parser) withByClause(f func(*Parser)) {
	saved := p.byClause
	p.byClause = p.b.newlinesStackLen()
	f(p)
	p.byClause = saved
}

// withTruncatedBuilder is createTruncatedBuilder(eofPosition): runs f with a top-level parser
// over a truncated builder.
func (p *Parser) withTruncatedBuilder(eofPosition uint32, f func(*Parser)) {
	saved := p.byClause
	p.byClause = -1
	p.b.pushEOFLimit(eofPosition)
	f(p)
	p.b.popEOFLimit()
	p.byClause = saved
}

// ---------------------------------------------------------------- AbstractKotlinParsing

func (p *Parser) getLastToken() Kind {
	i := 1
	currentOffset := int(p.b.currentOffset())
	for i <= currentOffset && WHITE_SPACE_OR_COMMENT.Contains(p.b.rawLookup(-i)) {
		i++
	}
	return p.b.rawLookup(-i)
}

func (p *Parser) expectMsg(expectation Kind, message string) bool {
	return p.expectWithRecovery(expectation, message, nil)
}

func (p *Parser) mark() Marker         { return p.b.mark() }
func (p *Parser) error(message string) { p.b.error(message) }

// expectWithRecovery: recoverySet nil is Java's null.
func (p *Parser) expectWithRecovery(expectation Kind, message string, recoverySet *TokenSet) bool {
	if p.expect(expectation) {
		return true
	}
	p.errorWithRecovery(message, recoverySet)
	return false
}

func (p *Parser) expectRS(expectation Kind, message string, recoverySet TokenSet) bool {
	return p.expectWithRecovery(expectation, message, &recoverySet)
}

func (p *Parser) expect(expectation Kind) bool {
	if p.at(expectation) {
		p.advance()
		return true
	}
	if expectation == IDENTIFIER && p.b.tokenTextIs("`") {
		p.advance()
	}
	return false
}

func (p *Parser) expectNoAdvance(expectation Kind, message string) {
	if p.at(expectation) {
		p.advance()
		return
	}
	p.error(message)
}

func (p *Parser) errorWithRecovery(message string, recoverySet *TokenSet) {
	tt := p.tt()
	reportOnly := true
	if rs := recoverySet; rs != nil {
		reportOnly = rs.Contains(tt) || tt == LBRACE || tt == RBRACE ||
			(rs.Contains(EOL_OR_SEMICOLON) && (p.eof() || tt == SEMICOLON || p.b.newlineBeforeCurrentToken()))
	}
	if reportOnly {
		p.error(message)
	} else {
		p.errorAndAdvance(message)
	}
}

func (p *Parser) errorAndAdvance(message string) { p.errorAndAdvanceN(message, 1) }

func (p *Parser) errorAndAdvanceN(message string, n int) {
	err := p.mark()
	p.advanceN(n)
	p.b.errorMarker(err, message)
}

func (p *Parser) eof() bool { return p.b.eof() }
func (p *Parser) advance()  { p.b.advanceLexer() }

func (p *Parser) advanceN(n int) {
	for range n {
		p.advance()
	}
}

func (p *Parser) advanceAt(current Kind) { p.b.advanceLexer() }

func (p *Parser) tt() Kind { return p.b.curTT }

// _at is the side-effect-free version of at().
func (p *Parser) _at(expectation Kind) bool {
	if p.b.curTT == expectation {
		return true
	}
	return expectation == EOL_OR_SEMICOLON && p.atEOLOrSemicolonSlow()
}

func (p *Parser) atEOLOrSemicolonSlow() bool {
	return p.eof() || p.b.curTT == SEMICOLON || p.b.newlineBeforeCurrentToken()
}

// at has an inlinable fast path; atSlow handles EOL_OR_SEMICOLON and soft keyword remapping.
func (p *Parser) at(expectation Kind) bool {
	if p.b.curTT == expectation {
		return true
	}
	return p.atSlow(expectation)
}

func (p *Parser) atSlow(expectation Kind) bool {
	if expectation == EOL_OR_SEMICOLON && p.atEOLOrSemicolonSlow() {
		return true
	}
	token := p.tt()
	if token == IDENTIFIER && expectation.IsSoftKeyword() {
		if k, ok := p.b.currentSoftKeyword(); ok && k == expectation {
			p.b.remapCurrentToken(expectation)
			return true
		}
	}
	if expectation == IDENTIFIER && token.IsSoftKeyword() {
		p.b.remapCurrentToken(IDENTIFIER)
		return true
	}
	return false
}

// _atSet is the side-effect-free version of atSet().
func (p *Parser) _atSet(set TokenSet) bool {
	if set.Contains(p.b.curTT) {
		return true
	}
	return set.Contains(EOL_OR_SEMICOLON) && p.atEOLOrSemicolonSlow()
}

func (p *Parser) atSet(set TokenSet) bool {
	if set.Contains(p.b.curTT) {
		return true
	}
	return p.atSetSlow(set)
}

func (p *Parser) atSetSlow(set TokenSet) bool {
	if set.Contains(EOL_OR_SEMICOLON) && p.atEOLOrSemicolonSlow() {
		return true
	}
	token := p.tt()
	if token == IDENTIFIER {
		if k, ok := p.b.currentSoftKeyword(); ok && set.Contains(k) {
			p.b.remapCurrentToken(k)
			return true
		}
	} else if set.Contains(IDENTIFIER) && token.IsSoftKeyword() {
		// set does not contain token here.
		p.b.remapCurrentToken(IDENTIFIER)
		return true
	}
	return false
}

func (p *Parser) lookahead(k int) Kind { return p.b.lookahead(k) }

func (p *Parser) consumeIf(token Kind) bool {
	if p.at(token) {
		p.advance()
		return true
	}
	return false
}

func (p *Parser) skipUntil(set TokenSet) {
	stopAtEOLOrSemi := set.Contains(EOL_OR_SEMICOLON)
	for !p.eof() && !set.Contains(p.tt()) && !(stopAtEOLOrSemi && p.at(EOL_OR_SEMICOLON)) {
		p.advance()
	}
}

func (p *Parser) errorUntil(message string, set TokenSet) {
	err := p.mark()
	p.skipUntil(set)
	p.b.errorMarker(err, message)
}

func (p *Parser) errorIf(marker Marker, condition bool, message string) {
	if condition {
		p.b.errorMarker(marker, message)
	} else {
		p.b.drop(marker)
	}
}

type optionalMarker struct {
	marker Marker
	has    bool
	offset uint32
}

func (p *Parser) optionalMarker(actuallyMark bool) optionalMarker {
	var m optionalMarker
	if actuallyMark {
		m.marker, m.has = p.mark(), true
	}
	m.offset = p.b.currentOffset()
	return m
}

func (p *Parser) optionalMarkerError(m optionalMarker, message string) {
	if !m.has {
		return
	}
	if m.offset == p.b.currentOffset() {
		p.b.drop(m.marker) // no empty errors
	} else {
		p.b.errorMarker(m.marker, message)
	}
}

// tokenStreamPredicate is `TokenStreamPredicate.matching(topLevel)`.
type tokenStreamPredicate func(p *Parser, topLevel bool) bool

// tokenStreamPattern is TokenStreamPattern + AbstractTokenStreamPattern with the two patterns of
// the port, FirstBefore (last false) and LastBefore (last true), as one concrete type so that it
// stays on the stack.
type tokenStreamPattern struct {
	last                         bool
	dontStopRightAfterOccurrence bool
	previousLookForResult        bool
	lookFor, stopAt              tokenStreamPredicate
	lastOccurrence               int64
}

// processToken is called on each token; true stops.
func (pt *tokenStreamPattern) processToken(p *Parser, offset int64, topLevel bool) bool {
	if !pt.last { // FirstBefore
		if pt.lookFor(p, topLevel) {
			pt.lastOccurrence = offset
			return true
		}
		return pt.stopAt(p, topLevel)
	}
	lookForResult := pt.lookFor(p, topLevel)
	if lookForResult {
		pt.lastOccurrence = offset
	}
	if pt.stopAt(p, topLevel) && topLevel && (!pt.dontStopRightAfterOccurrence || !pt.previousLookForResult) {
		return true
	}
	pt.previousLookForResult = lookForResult
	return false
}

// matchTokenStreamPredicate returns the position where the pattern matched, -1 if none.
func (p *Parser) matchTokenStreamPredicate(pattern *tokenStreamPattern) int64 {
	currentPosition := p.mark()
	var angle, braces, parens, brackets int32
	for !p.eof() {
		topLevel := braces == 0 && brackets == 0 && parens == 0 && angle == 0
		if pattern.processToken(p, int64(p.b.currentOffset()), topLevel) {
			break
		}
		// The Java version keeps a stack of open brackets only for handleUnmatchedClosing,
		// which has no observable effect.
		switch p.tt() {
		case LPAR:
			parens++
		case LT:
			angle++
		case LBRACE:
			braces++
		case LBRACKET:
			brackets++
		case RPAR:
			parens--
		case GT:
			angle--
		case RBRACE:
			braces--
		case RBRACKET:
			brackets--
		}
		p.advance()
	}
	p.b.rollbackTo(currentPosition)
	return pattern.lastOccurrence
}

func (p *Parser) eol() bool { return p.b.newlineBeforeCurrentToken() || p.eof() }

func (p *Parser) closeDeclarationWithCommentBinders(marker Marker, elementType Kind, precedingNonDocComments bool) {
	p.b.done(marker, elementType)
	left := BinderPrecedingDocComments
	if precedingNonDocComments {
		left = BinderPrecedingComments
	}
	p.b.setCustomEdgeTokenBinders(marker, left, BinderTrailingComments)
}
