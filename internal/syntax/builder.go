package syntax

// Port of crates/kestrel_syntax/src/builder.rs: emulation of IntelliJ's `PsiBuilderImpl` + Kotlin's
// `SemanticWhitespaceAwarePsiBuilderImpl`. The whitespace binders are ports of
// `KotlinWhitespaceAndCommentsBinders.kt` (Kotlin project, Apache-2.0).
//
// Every slice of the builder is kept between files (reset to length 0), so a Parser that is
// reused allocates only the output tree.

import "bytes"

// Marker is a PsiBuilder marker.
type Marker uint32

// Binder is a whitespace/comment edge binder.
type Binder uint8

const (
	BinderDefaultLeft Binder = iota
	BinderDefaultRight
	BinderGreedyRight
	BinderPrecedingComments
	BinderPrecedingDocComments
	BinderTrailingComments
	BinderPrecedingAllComments
	BinderTrailingAllComments
	BinderDoNotBindAnything
	BinderBindFirstShebangWithWhitespaceOnly
	BinderPrecedingAll
	BinderTrailingAll
	binderNone // "keep the current binder" in setCustomEdgeTokenBinders
)

func lineBreaks(s []byte) int { return bytes.Count(s, []byte{'\n'}) }

// edge returns the edge position within tokens (0..=len); text(i) is the text of tokens[i].
func (bd Binder) edge(tokens []Kind, text func(int) []byte) int {
	n := len(tokens)
	switch bd {
	case BinderDefaultLeft, BinderGreedyRight, BinderTrailingAll:
		return n
	case BinderDefaultRight, BinderDoNotBindAnything, BinderPrecedingAll:
		return 0
	case BinderPrecedingDocComments:
		if n == 0 {
			return 0
		}
		for idx := n - 1; idx >= 0; idx-- {
			if tokens[idx] == DOC_COMMENT {
				return idx
			}
		}
		return n
	case BinderPrecedingComments:
		if n == 0 {
			return 0
		}
		for idx := n - 1; idx >= 0; idx-- {
			if tokens[idx] == DOC_COMMENT {
				return idx
			}
		}
		result := n
		for idx := n - 1; idx >= 0; idx-- {
			t := tokens[idx]
			if t == WHITE_SPACE {
				if lineBreaks(text(idx)) > 1 {
					break
				}
			} else if t.IsComment() {
				if idx == 0 || (tokens[idx-1] == WHITE_SPACE && bytes.IndexByte(text(idx-1), '\n') >= 0) {
					result = idx
				}
			} else {
				break
			}
		}
		return result
	case BinderTrailingComments:
		if n == 0 {
			return 0
		}
		result := 0
		for idx := 0; idx < n; idx++ {
			t := tokens[idx]
			if t == WHITE_SPACE {
				if bytes.IndexByte(text(idx), '\n') >= 0 {
					break
				}
			} else if t == EOL_COMMENT || t == BLOCK_COMMENT {
				result = idx + 1
			} else {
				break
			}
		}
		return result
	case BinderPrecedingAllComments:
		if n > 0 && tokens[0] == WHITE_SPACE {
			return 1
		}
		return 0
	case BinderTrailingAllComments:
		if n == 0 {
			return 0
		}
		if tokens[n-1] == WHITE_SPACE {
			return n - 1
		}
		return n
	case BinderBindFirstShebangWithWhitespaceOnly:
		if n > 0 && tokens[0] == SHEBANG_COMMENT {
			if n > 1 && tokens[1] == WHITE_SPACE {
				return 2
			}
			return 1
		}
		return 0
	}
	panic("unknown binder")
}

type prodKind uint8

const (
	prodStart prodKind = iota
	prodDone
	prodErrorItem // `PsiBuilder.error(message)`: an empty error element
)

// prod is a production. While parsing, productions form a doubly linked list in the prods
// arena (precede, drop and rollbackTo are O(1)); finish linearizes it.
type prod struct {
	kind prodKind
	// Marker id (start/done) or message id (error item).
	id     uint32
	lexeme uint32
	prev   uint32
	next   uint32
}

const nilIdx = ^uint32(0)

type markerData struct {
	kind      Kind
	left      Binder
	right     Binder
	collapsed bool
	// Root of a lazily reparsed element: it was built by a separate `PsiBuilder`.
	lazyRoot bool
	message  int32 // -1: none
	lexeme   uint32
	// Arena index of the marker's start production.
	start uint32
}

type lazyFrame struct {
	end       int
	eofLimits []uint32
	// Last production before the region (its root marker start follows it).
	tailBefore uint32
}

var complexTokens = NewTokenSet(SAFE_ACCESS, ERROR_SAFE_ACCESS, ELVIS, EXCLEXCL)

// Builder is reused between files; all slices keep their capacity.
type Builder struct {
	text   []byte
	kinds  []Kind
	starts []uint32
	// Current raw lexeme index (always skipped past whitespace and comments).
	cur             int
	prods           []prod
	head, tail      uint32
	markers         []markerData
	messages        []string
	newlinesEnabled []bool
	joinComplex     []bool
	curTT           Kind // cached tt()
	joining         bool // cached top of joinComplex
	truncLimit      uint32
	eofLimits       []uint32
	// Effective lexeme count: the end of the current lazy-reparse region.
	end        int
	origKinds  []Kind
	lazyFrames []lazyFrame
	// For each lexeme, the soft keyword with the same text (LAST if none, 0 if not computed yet).
	softKeywords []Kind
	// For each LBRACE lexeme, the matching RBRACE lexeme (or nilIdx).
	braceMatch []uint32
	// For each lexeme index i, the first brace lexeme at or after i (len if none).
	nextBrace []uint32
	open      []int

	// build_tree scratch
	stack          []uint32
	lazyErrorStack []lazyErr
}

type lazyErr struct {
	id    uint32
	index int
}

func resize[T any](s []T, n int) []T {
	if cap(s) < n {
		return make([]T, n, n+n/4)
	}
	return s[:n]
}

func (b *Builder) reset(text []byte, tokens Tokens) {
	end := len(tokens.Kinds)
	b.text = text
	b.kinds = append(b.kinds[:0], tokens.Kinds...)
	b.starts = tokens.Starts
	b.origKinds = tokens.Kinds
	b.cur = 0
	b.prods = b.prods[:0]
	b.head, b.tail = nilIdx, nilIdx
	b.markers = b.markers[:0]
	b.messages = b.messages[:0]
	b.newlinesEnabled = append(b.newlinesEnabled[:0], true)
	b.joinComplex = append(b.joinComplex[:0], true)
	b.joining = true
	b.curTT = EOF
	b.truncLimit = ^uint32(0)
	b.eofLimits = b.eofLimits[:0]
	b.end = end
	b.lazyFrames = b.lazyFrames[:0]
	b.braceMatch = resize(b.braceMatch, end)
	b.nextBrace = resize(b.nextBrace, end+1)
	b.softKeywords = resize(b.softKeywords, end)
	clear(b.softKeywords)
	b.open = b.open[:0]
	// One backward pass for nextBrace, one forward pass for braceMatch (only LBRACE entries are
	// ever read).
	next := uint32(end)
	b.nextBrace[end] = next
	for i := end - 1; i >= 0; i-- {
		if k := tokens.Kinds[i]; k == LBRACE || k == RBRACE {
			next = uint32(i)
		}
		b.nextBrace[i] = next
	}
	for i := int(next); i < end; i = int(b.nextBrace[i+1]) {
		if tokens.Kinds[i] == LBRACE {
			b.braceMatch[i] = nilIdx
			b.open = append(b.open, i)
		} else if n := len(b.open); n > 0 {
			b.braceMatch[b.open[n-1]] = uint32(i)
			b.open = b.open[:n-1]
		}
	}
	b.skipWS()
}

func (b *Builder) skipWS() {
	for b.cur < b.end && b.kinds[b.cur].IsTrivia() {
		b.cur++
	}
	b.refreshTT()
}

// refreshTT recomputes the cached tt() whenever the position, the current token kind or the
// joining/truncation state changes.
func (b *Builder) refreshTT() {
	switch {
	case b.eof():
		b.curTT = EOF
	case b.joining:
		b.curTT = b.joined(b.kinds[b.cur], b.cur+1)
	default:
		b.curTT = b.kinds[b.cur]
	}
}

func (b *Builder) rawKind(idx int) Kind {
	if idx < 0 || idx >= b.end {
		return EOF
	}
	return b.kinds[idx]
}

func (b *Builder) rawEOF() bool { return b.cur >= b.end }

func (b *Builder) eof() bool { return b.cur >= b.end || b.starts[b.cur] >= b.truncLimit }

func (b *Builder) syncStateCache() {
	b.joining = b.joinComplex[len(b.joinComplex)-1]
	b.truncLimit = ^uint32(0)
	if n := len(b.eofLimits); n > 0 {
		b.truncLimit = b.eofLimits[n-1]
	}
	b.refreshTT()
}

// tt is `getTokenType()` with complex token joining; EOF at the end.
func (b *Builder) tt() Kind { return b.curTT }

func (b *Builder) joined(raw Kind, nextRawIdx int) Kind {
	switch raw {
	case QUEST:
		switch b.rawKind(nextRawIdx) {
		case DOT:
			return SAFE_ACCESS
		case COLON:
			return ELVIS
		}
	case EXCL:
		if b.rawKind(nextRawIdx) == EXCL {
			return EXCLEXCL
		}
	case OR:
		if b.rawKind(nextRawIdx) == DOT {
			return ERROR_SAFE_ACCESS
		}
	}
	return raw
}

// currentSoftKeyword is the soft keyword whose text equals the current token's text, or 0/false.
func (b *Builder) currentSoftKeyword() (Kind, bool) {
	if b.eof() {
		return 0, false
	}
	k := b.softKeywords[b.cur]
	if k == 0 {
		var ok bool
		k, ok = SoftKeywordFromText(b.text[b.starts[b.cur]:b.starts[b.cur+1]])
		if !ok {
			k = LAST
		}
		b.softKeywords[b.cur] = k
	}
	return k, k != LAST
}

// tokenText is the current token's text; ok is false at EOF.
func (b *Builder) tokenText() ([]byte, bool) {
	if b.eof() {
		return nil, false
	}
	if b.joining {
		switch b.tt() {
		case ELVIS:
			return []byte("?:"), true
		case SAFE_ACCESS:
			return []byte("?."), true
		case ERROR_SAFE_ACCESS:
			return []byte("|."), true
		case EXCLEXCL:
			return []byte("!!"), true
		}
	}
	return b.text[b.starts[b.cur]:b.starts[b.cur+1]], true
}

func (b *Builder) tokenTextIs(s string) bool {
	t, ok := b.tokenText()
	return ok && string(t) == s
}

func (b *Builder) rawAdvance() {
	if b.cur < b.end {
		b.cur++
	}
	b.skipWS()
}

func (b *Builder) advanceLexer() {
	if b.rawEOF() {
		return
	}
	if !b.joining {
		b.rawAdvance()
		return
	}
	// `SemanticWhitespaceAwarePsiBuilderImpl.getTokenType()`: not affected by truncation, so
	// the cached tt (EOF when truncated) is only usable before the truncation point.
	tt := b.curTT
	if tt == EOF {
		tt = b.joined(b.kinds[b.cur], b.cur+1)
	}
	if complexTokens.Contains(tt) {
		m := b.mark()
		b.rawAdvance()
		b.rawAdvance()
		b.collapse(m, tt)
	} else {
		b.rawAdvance()
	}
}

// lookahead is `lookAhead(steps)`: the non-trivia token steps ahead (with joining).
func (b *Builder) lookahead(steps int) Kind {
	if n := len(b.eofLimits); n > 0 {
		// Truncated builder semantics.
		if b.eof() {
			return EOF
		}
		raw := b.rawLookaheadSteps(steps)
		if b.rawTokenTypeStart(raw) >= b.eofLimits[n-1] {
			return EOF
		}
		return b.rawLookup(raw)
	}
	if !b.joining {
		return b.plainLookahead(steps)
	}
	if complexTokens.Contains(b.tt()) {
		return b.plainLookahead(steps + 1)
	}
	// getJoinedTokenType(super.lookAhead(steps), 2): the raw lookup is relative to the current
	// lexeme, mirroring the original implementation.
	return b.joined(b.plainLookahead(steps), b.cur+2)
}

func (b *Builder) rawLookaheadSteps(steps int) int {
	cur := 0
	for ; steps > 0; steps-- {
		cur++
		t := b.rawLookup(cur)
		for t != EOF && t.IsTrivia() {
			cur++
			t = b.rawLookup(cur)
		}
	}
	return cur
}

// plainLookahead is PsiBuilderImpl.lookAhead: skips whitespace and comments.
func (b *Builder) plainLookahead(steps int) Kind {
	idx := b.cur
	for ; steps > 0; steps-- {
		idx++
		for idx < b.end && b.kinds[idx].IsTrivia() {
			idx++
		}
	}
	if idx < b.end {
		return b.kinds[idx]
	}
	return EOF
}

func (b *Builder) rawLookup(steps int) Kind { return b.rawKind(b.cur + steps) }

func (b *Builder) rawTokenTypeStart(steps int) uint32 {
	idx := b.cur + steps
	if idx < 0 {
		return 0
	}
	return b.starts[min(idx, b.end)]
}

func (b *Builder) currentOffset() uint32 { return b.starts[min(b.cur, b.end)] }

func (b *Builder) currentLexeme() int { return b.cur }

func (b *Builder) remapCurrentToken(kind Kind) {
	if b.cur < b.end {
		b.kinds[b.cur] = kind
	}
	b.refreshTT()
}

func (b *Builder) newlineBeforeCurrentToken() bool {
	if !b.newlinesEnabled[len(b.newlinesEnabled)-1] {
		return false
	}
	// The truncated builder delegates this call, so its EOF position is not taken into account.
	if b.rawEOF() {
		return true
	}
	for i := b.cur - 1; i >= 0; i-- {
		k := b.kinds[i]
		if k.IsComment() {
			continue
		}
		if k != WHITE_SPACE {
			break
		}
		if bytes.IndexByte(b.text[b.starts[i]:b.starts[i+1]], '\n') >= 0 {
			return true
		}
	}
	return false
}

func (b *Builder) disableNewlines() { b.newlinesEnabled = append(b.newlinesEnabled, false) }
func (b *Builder) enableNewlines()  { b.newlinesEnabled = append(b.newlinesEnabled, true) }
func (b *Builder) restoreNewlinesState() {
	if len(b.newlinesEnabled) <= 1 {
		panic("restoreNewlinesState without a matching enable/disable")
	}
	b.newlinesEnabled = b.newlinesEnabled[:len(b.newlinesEnabled)-1]
}
func (b *Builder) newlinesStackLen() int { return len(b.newlinesEnabled) }
func (b *Builder) enableJoiningComplexTokens() {
	b.joinComplex = append(b.joinComplex, true)
	b.syncStateCache()
}
func (b *Builder) disableJoiningComplexTokens() {
	b.joinComplex = append(b.joinComplex, false)
	b.syncStateCache()
}
func (b *Builder) restoreJoiningComplexTokensState() {
	b.joinComplex = b.joinComplex[:len(b.joinComplex)-1]
	b.syncStateCache()
}

// enterLazy emulates IntelliJ's lazy reparse of a collapsed BLOCK/LAMBDA_EXPRESSION: the region
// from the current token to raw lexeme end is parsed as if it were a separate file (fresh lexer
// token kinds, no truncation, joining enabled, EOF at end).
func (b *Builder) enterLazy(end int) {
	copy(b.kinds[b.cur:end], b.origKinds[b.cur:end])
	b.lazyFrames = append(b.lazyFrames, lazyFrame{end: b.end, eofLimits: b.eofLimits, tailBefore: b.tail})
	b.eofLimits = nil
	b.end = end
	b.joinComplex = append(b.joinComplex, true)
	b.newlinesEnabled = append(b.newlinesEnabled, true)
	b.syncStateCache()
}

// exitLazy leaves the region entered by enterLazy. Tokens the reparse left unconsumed are
// included in the region's root node (the last done marker), like PsiBuilderImpl does.
func (b *Builder) exitLazy() {
	if b.cur < b.end {
		b.prods[b.tail].lexeme = uint32(b.end)
		b.cur = b.end
	}
	n := len(b.lazyFrames)
	if n == 0 {
		panic("unbalanced exitLazy")
	}
	frame := b.lazyFrames[n-1]
	b.lazyFrames = b.lazyFrames[:n-1]
	rootIdx := b.head
	if frame.tailBefore != nilIdx {
		rootIdx = b.prods[frame.tailBefore].next
	}
	b.markers[b.prods[rootIdx].id].lazyRoot = true
	b.end = frame.end
	b.eofLimits = frame.eofLimits
	b.joinComplex = b.joinComplex[:len(b.joinComplex)-1]
	b.newlinesEnabled = b.newlinesEnabled[:len(b.newlinesEnabled)-1]
	b.syncStateCache()
	b.skipWS()
}

// skipBalancedBlock is the fast path of `KotlinParsing.advanceBalancedBlock` (brace count 1 at
// the current position): it moves past the `}` closing the current block. A block that is not
// closed before EOF (no brace left, or an inner `{` without a match: brace matching is a stack,
// so the outer block cannot close either) moves to EOF, where the token-by-token loop would end
// too; that keeps nested unclosed lambdas linear instead of quadratic. It returns false without
// moving under a truncated builder, where the caller runs the token-by-token loop.
func (b *Builder) skipBalancedBlock() bool {
	if len(b.eofLimits) != 0 {
		return false
	}
	i := b.cur
	for {
		nb := int(b.nextBrace[min(i, b.end)])
		if nb >= b.end {
			break
		}
		if b.kinds[nb] == RBRACE {
			b.cur = nb + 1
			b.skipWS()
			return true
		}
		m := b.braceMatch[nb]
		if m == nilIdx || int(m) >= b.end {
			break
		}
		i = int(m) + 1
	}
	b.cur = b.end
	b.refreshTT()
	return true
}

// lastConsumedEnd is the raw lexeme index just past the last non-trivia token before the
// current position.
func (b *Builder) lastConsumedEnd() int {
	i := b.cur
	for i > 0 && b.kinds[i-1].IsTrivia() {
		i--
	}
	return i
}

func (b *Builder) pushEOFLimit(offset uint32) {
	b.eofLimits = append(b.eofLimits, offset)
	b.syncStateCache()
}

func (b *Builder) popEOFLimit() {
	b.eofLimits = b.eofLimits[:len(b.eofLimits)-1]
	b.syncStateCache()
}

func (b *Builder) pushBack(kind prodKind, id, lexeme uint32) uint32 {
	if len(b.prods) >= int(nilIdx) {
		panic(errArenaFull)
	}
	idx := uint32(len(b.prods))
	b.prods = append(b.prods, prod{kind, id, lexeme, b.tail, nilIdx})
	if b.tail == nilIdx {
		b.head = idx
	} else {
		b.prods[b.tail].next = idx
	}
	b.tail = idx
	return idx
}

func (b *Builder) insertBefore(node uint32, kind prodKind, id, lexeme uint32) uint32 {
	if len(b.prods) >= int(nilIdx) {
		panic(errArenaFull)
	}
	idx := uint32(len(b.prods))
	prev := b.prods[node].prev
	b.prods = append(b.prods, prod{kind, id, lexeme, prev, node})
	if prev == nilIdx {
		b.head = idx
	} else {
		b.prods[prev].next = idx
	}
	b.prods[node].prev = idx
	return idx
}

func (b *Builder) newMarker(lexeme uint32) Marker {
	if len(b.markers) >= int(noMarker) {
		panic(errArenaFull)
	}
	id := uint32(len(b.markers))
	b.markers = append(b.markers, markerData{kind: ERROR_ELEMENT, left: BinderDefaultLeft, right: BinderDefaultRight, message: -1, lexeme: lexeme, start: nilIdx})
	return Marker(id)
}

func (b *Builder) mark() Marker {
	m := b.newMarker(uint32(b.cur))
	b.markers[m].start = b.pushBack(prodStart, uint32(m), uint32(b.cur))
	return m
}

func (b *Builder) done(m Marker, kind Kind) {
	b.markers[m].kind = kind
	b.bindEmptyLeftBound(m, b.cur)
	b.pushBack(prodDone, uint32(m), uint32(b.cur))
}

// bindEmptyLeftBound is `processDone`: empty elements of left-bound types (the error element and
// Kotlin's KtLeftBoundNodeTypes) are bound to the preceding whitespace.
func (b *Builder) bindEmptyLeftBound(m Marker, end int) {
	md := &b.markers[m]
	if md.kind != ERROR_ELEMENT && md.kind != CONSTRUCTOR_DELEGATION_CALL && md.kind != CONSTRUCTOR_DELEGATION_REFERENCE {
		return
	}
	for _, k := range b.kinds[min(int(md.lexeme), end):end] {
		if !k.IsTrivia() {
			return
		}
	}
	md.left = BinderDefaultRight
}

func (b *Builder) collapse(m Marker, kind Kind) {
	b.done(m, kind)
	b.markers[m].collapsed = true
}

func (b *Builder) drop(m Marker) {
	node := b.markers[m].start
	prev, next := b.prods[node].prev, b.prods[node].next
	if prev == nilIdx {
		b.head = next
	} else {
		b.prods[prev].next = next
	}
	if next == nilIdx {
		b.tail = prev
	} else {
		b.prods[next].prev = prev
	}
}

func (b *Builder) rollbackTo(m Marker) {
	lexeme, start := b.markers[m].lexeme, b.markers[m].start
	b.cur = int(lexeme)
	b.refreshTT()
	prev := b.prods[start].prev
	b.tail = prev
	if prev == nilIdx {
		b.head = nilIdx
	} else {
		b.prods[prev].next = nilIdx
	}
}

func (b *Builder) precede(m Marker) Marker {
	lexeme, node := b.markers[m].lexeme, b.markers[m].start
	p := b.newMarker(lexeme)
	b.markers[p].start = b.insertBefore(node, prodStart, uint32(p), lexeme)
	return p
}

func (b *Builder) doneBefore(m Marker, kind Kind, before Marker) {
	b.markers[m].kind = kind
	lexeme, node := b.markers[before].lexeme, b.markers[before].start
	b.bindEmptyLeftBound(m, int(lexeme))
	b.insertBefore(node, prodDone, uint32(m), lexeme)
}

func (b *Builder) internMessage(msg string) int32 {
	if len(b.messages) >= 1<<31-1 {
		panic(errArenaFull)
	}
	b.messages = append(b.messages, msg)
	return int32(len(b.messages) - 1)
}

// errorMarker is `marker.error(message)`.
func (b *Builder) errorMarker(m Marker, msg string) {
	b.markers[m].message = b.internMessage(msg)
	b.done(m, ERROR_ELEMENT)
}

// errorBefore is `marker.errorBefore(message, before)`.
func (b *Builder) errorBefore(m Marker, msg string, before Marker) {
	b.markers[m].message = b.internMessage(msg)
	b.doneBefore(m, ERROR_ELEMENT, before)
}

// error is `builder.error(message)`.
func (b *Builder) error(msg string) {
	if b.tail != nilIdx {
		if last := b.prods[b.tail]; last.kind == prodErrorItem && last.lexeme == uint32(b.cur) {
			return
		}
	}
	b.pushBack(prodErrorItem, uint32(b.internMessage(msg)), uint32(b.cur))
}

// setCustomEdgeTokenBinders: binderNone keeps a side unchanged.
func (b *Builder) setCustomEdgeTokenBinders(m Marker, left, right Binder) {
	md := &b.markers[m]
	if left != binderNone {
		md.left = left
	}
	if right != binderNone {
		md.right = right
	}
}

// finish builds the tree into t. The parser must have opened a root marker first and closed it
// last.
func (b *Builder) finish(t *Tree) {
	if b.head == nilIdx || b.head == b.tail {
		panic("root marker missing")
	}
	nLex := uint32(len(b.kinds))
	b.prods[b.head].lexeme = 0
	b.prods[b.tail].lexeme = nLex
	b.buildTree(t)
}

func (b *Builder) binderOf(p *prod) Binder {
	switch p.kind {
	case prodStart:
		return b.markers[p.id].left
	case prodDone:
		return b.markers[p.id].right
	}
	return BinderDefaultRight
}

// balanced is `PsiBuilderImpl.balanceWhiteSpaces` for one production: its lexeme after binding
// the whitespace and comments around it. prevLex is the balanced lexeme of the previous
// production (in the original also lastIndex, which always equals it).
func (b *Builder) balanced(item *prod, prevLex int) int {
	lastIndex := prevLex
	nLex := len(b.kinds)
	wsStart := max(int(item.lexeme), lastIndex)
	for wsStart > prevLex && b.kinds[wsStart-1].IsTrivia() {
		wsStart--
	}
	wsEnd := int(item.lexeme)
	for wsEnd < nLex && b.kinds[wsEnd].IsTrivia() {
		wsEnd++
	}
	if wsStart == wsEnd {
		return max(int(item.lexeme), wsStart)
	}
	switch bd := b.binderOf(item); bd {
	case BinderDefaultRight, BinderDoNotBindAnything, BinderPrecedingAll:
		return wsStart
	case BinderDefaultLeft, BinderGreedyRight, BinderTrailingAll:
		return wsEnd
	default:
		return wsStart + bd.edge(b.kinds[wsStart:wsEnd], func(k int) []byte {
			j := wsStart + k
			return b.text[b.starts[j]:b.starts[j+1]]
		})
	}
}

func (b *Builder) buildTree(t *Tree) {
	nLex := len(b.kinds)
	// Node indices are uint32 and nilIdx marks the root's parent.
	if len(b.prods)+nLex >= int(nilIdx) {
		panic(errArenaFull)
	}
	t.reset(b.text, len(b.prods)+nLex)
	kinds, nstarts, parents, ends := t.kinds, t.starts, t.parents, t.subtreeEnd
	n := uint32(0) // nodes built
	stack := b.stack[:0]
	parent := nilIdx // top of stack
	lex := 0
	starts := b.starts
	// `prepareLightTree` drops an error item at the same (balanced) lexeme as the previous one.
	lastErrorIndex := -1
	// Saved lastErrorIndex of enclosing builders while inside lazily reparsed elements.
	lazyStack := b.lazyErrorStack[:0]
	prods := b.prods
	// Whitespace balancing is fused into this walk: every production except the root's start
	// (lexeme 0) and done (nLex) is balanced when it is reached, in list order.
	// lastIndex is the balanced lexeme of the previous production (the original's prevLex and
	// lastIndex are always equal here).
	lastIndex := 0
	head, tail := b.head, b.tail
	for i := head; i != nilIdx; {
		if i != head && i != tail {
			l := b.balanced(&prods[i], lastIndex)
			prods[i].lexeme = uint32(l)
			lastIndex = l
		}
		p := prods[i]
		target := int(p.lexeme)
		// `PsiBuilderImpl.insertLeaves` skips zero-length tokens (e.g. DANGLING_NEWLINE).
		for ; lex < target; lex++ {
			if a, e := starts[lex], starts[lex+1]; a != e {
				kinds[n], nstarts[n], parents[n], ends[n] = b.kinds[lex], a, parent, n+1
				n++
			}
		}
		switch p.kind {
		case prodStart:
			md := &b.markers[p.id]
			if md.collapsed {
				// Find the matching done and emit a single leaf.
				j := p.next
				for {
					if j != tail {
						l := b.balanced(&prods[j], lastIndex)
						prods[j].lexeme = uint32(l)
						lastIndex = l
					}
					if prods[j].kind == prodDone && prods[j].id == p.id {
						break
					}
					j = prods[j].next
				}
				endLex := max(int(prods[j].lexeme), lex)
				if a, e := starts[lex], starts[endLex]; a != e {
					kinds[n], nstarts[n], parents[n], ends[n] = md.kind, a, parent, n+1
					n++
				}
				lex = endLex
				i = prods[j].next
				continue
			}
			kinds[n], nstarts[n], parents[n], ends[n] = md.kind, starts[min(lex, nLex)], parent, 0
			if md.message >= 0 {
				t.errors = append(t.errors, treeError{n, b.messages[md.message]})
			}
			if md.lazyRoot {
				lazyStack = append(lazyStack, lazyErr{p.id, lastErrorIndex})
				lastErrorIndex = -1
			}
			stack = append(stack, n)
			parent = n
			n++
		case prodDone:
			if k := len(lazyStack); k > 0 && lazyStack[k-1].id == p.id {
				lastErrorIndex = lazyStack[k-1].index
				lazyStack = lazyStack[:k-1]
			}
			k := len(stack)
			if k == 0 {
				panic("unbalanced done")
			}
			ends[stack[k-1]] = n
			stack = stack[:k-1]
			parent = nilIdx
			if k > 1 {
				parent = stack[k-2]
			}
		case prodErrorItem:
			if target == lastErrorIndex {
				break
			}
			lastErrorIndex = target
			kinds[n], nstarts[n], parents[n], ends[n] = ERROR_ELEMENT, starts[min(lex, nLex)], parent, n+1
			t.errors = append(t.errors, treeError{n, b.messages[p.id]})
			n++
		}
		i = p.next
	}
	b.stack = stack
	b.lazyErrorStack = lazyStack
	t.finish(int(n))
}
