package lint

// ktlint rule Indentation (port of rules/ktlint/indentation.rs): the indent contexts of
// ktlint's IndentationRule on a stack, their indents in one byte arena (see ktlint_rules1.go for the license).

import (
	"strconv"
	"strings"
	"sync"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("Indentation", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &indentationRule{style: ktCodeStyle(cfg), ic: indentConfigFrom(cfg), arrowOnNewLine: cfg.Bool("indentWhenArrowOnNewLine", false)}
		return ruleFunc(r.check), nil
	})
}

const (
	kdocContinuationIndent           = 1
	typeConstraintContinuationIndent = 6
)

type indentationRule struct {
	style          codeStyle
	ic             *indentConfig
	arrowOnNewLine bool
}

// indentStates recycles the context stacks and indent arenas of finished files.
var indentStates = sync.Pool{New: func() any {
	return &indentState{stack: make([]indentContext, 0, 64), arena: make([]byte, 0, 1024)}
}}

func (r *indentationRule) check(ctx *FileContext) {
	s := indentStates.Get().(*indentState)
	*s = indentState{
		t:              ctx.Tree,
		ctx:            ctx,
		official:       r.style == styleKtlintOfficial,
		style:          r.style,
		indent:         r.ic.indent,
		tab:            r.ic.tab,
		arrowOnNewLine: r.arrowOnNewLine,
		stack:          s.stack[:0],
		arena:          s.arena[:0],
		open:           s.open,
	}
	s.walk()
	s.t, s.ctx = nil, nil
	indentStates.Put(s)
}

// walk visits all nodes depth-first (root included): beforeVisit on entering, afterVisit on
// leaving a node.
func (s *indentState) walk() {
	t := s.t
	open := s.open[:0]
	for i, n := NodeID(0), NodeID(t.Len()); i < n; i++ {
		for len(open) > 0 && t.SubtreeEnd(open[len(open)-1]) <= i {
			top := open[len(open)-1]
			open = open[:len(open)-1]
			s.afterVisit(top)
		}
		s.beforeVisit(i)
		open = append(open, i)
	}
	for len(open) > 0 {
		top := open[len(open)-1]
		open = open[:len(open)-1]
		s.afterVisit(top)
	}
	s.open = open
}

// span is a range of the indent arena.
type span struct{ start, len uint32 }

type indKind int

const (
	indEmpty indKind = iota
	indOne
	indTwo
	indSpaces
	indCopy
)

// ind is the source of an indent string of a new context.
type ind struct {
	kind indKind
	n    uint32
	copy span
}

var (
	iEmpty = ind{kind: indEmpty}
	iOne   = ind{kind: indOne}
	iTwo   = ind{kind: indTwo}
)

func iSpaces(n uint32) ind { return ind{kind: indSpaces, n: n} }
func iCopy(s span) ind     { return ind{kind: indCopy, copy: s} }

type nodeIndKind int

const (
	nodeCurrent nodeIndKind = iota
	nodeCurrentPlusOne
	nodeCopy
)

// startCtx are the arguments of startIndentContext (with ktlint's defaults).
type startCtx struct {
	from        NodeID
	to          NodeID
	hasTo       bool
	node        nodeIndKind
	nodeCopy    span
	child       ind
	first, last ind
	hasFirst    bool
	hasLast     bool
	activated   bool
}

func newStart(from NodeID) startCtx { return startCtx{from: from, child: iOne} }

func (s startCtx) withTo(to NodeID) startCtx       { s.to, s.hasTo = to, true; return s }
func (s startCtx) withChild(c ind) startCtx        { s.child = c; return s }
func (s startCtx) withFirst(c ind) startCtx        { s.first, s.hasFirst = c, true; return s }
func (s startCtx) withLast(c ind) startCtx         { s.last, s.hasLast = c, true; return s }
func (s startCtx) withActivated() startCtx         { s.activated = true; return s }
func (s startCtx) withNode(k nodeIndKind) startCtx { s.node = k; return s }

type indentContext struct {
	from, to                                                   NodeID
	nodeIndent, firstChildIndent, childIndent, lastChildIndent span
	activated                                                  bool
	arenaMark                                                  uint32
}

type indentState struct {
	t              *Tree
	ctx            *FileContext
	official       bool
	style          codeStyle
	indent         string
	tab            bool
	arrowOnNewLine bool
	stack          []indentContext
	arena          []byte
	// open are the nodes entered and not yet left by walk.
	open []NodeID
}

// lastNode is lastChildLeafOrSelf20: the last node of the subtree in preorder.
func lastNode(t *Tree, id NodeID) NodeID { return t.SubtreeEnd(id) - 1 }

func kindOf(t *Tree, n NodeID, ok bool) (Kind, bool) {
	if !ok {
		return 0, false
	}
	return t.Kind(n), true
}

func isKindOK(t *Tree, n NodeID, ok bool, k Kind) bool { return ok && t.Kind(n) == k }

func (s *indentState) spanBytes(sp span) []byte { return s.arena[sp.start : sp.start+sp.len] }

func (s *indentState) write(i ind) span {
	start := len(s.arena)
	switch i.kind {
	case indOne:
		s.arena = append(s.arena, s.indent...)
	case indTwo:
		s.arena = append(s.arena, s.indent...)
		s.arena = append(s.arena, s.indent...)
	case indSpaces:
		for k := uint32(0); k < i.n; k++ {
			s.arena = append(s.arena, ' ')
		}
	case indCopy:
		s.arena = append(s.arena, s.arena[i.copy.start:i.copy.start+i.copy.len]...)
	}
	return span{uint32(start), uint32(len(s.arena) - start)}
}

// currentIndent is currentIndent() as (node indent, child indent if activated).
func (s *indentState) currentIndent() (span, span) {
	if len(s.stack) == 0 {
		return span{}, span{}
	}
	c := s.stack[len(s.stack)-1]
	if c.activated {
		return c.nodeIndent, c.childIndent
	}
	return c.nodeIndent, span{}
}

func (s *indentState) start(st startCtx) NodeID {
	mark := uint32(len(s.arena))
	var nodeIndent span
	if st.node == nodeCopy {
		nodeIndent = s.write(iCopy(st.nodeCopy))
	} else {
		a, b := s.currentIndent()
		start := uint32(len(s.arena))
		s.write(iCopy(a))
		s.write(iCopy(b))
		if st.node == nodeCurrentPlusOne {
			s.write(iOne)
		}
		nodeIndent = span{start, uint32(len(s.arena)) - start}
	}
	child := s.write(st.child)
	first, last := child, child
	if st.hasFirst {
		first = s.write(st.first)
	}
	if st.hasLast {
		last = s.write(st.last)
	}
	to := st.to
	if !st.hasTo {
		to = lastNode(s.t, st.from)
	}
	s.stack = append(s.stack, indentContext{from: st.from, to: to, nodeIndent: nodeIndent, firstChildIndent: first,
		childIndent: child, lastChildIndent: last, activated: st.activated, arenaMark: mark})
	return st.from
}

// prevCodeLeafOf is IndentContext.prevCodeLeaf() (from itself on malformed code without one).
func (s *indentState) prevCodeLeafOf(from NodeID) NodeID {
	if l, ok := s.t.KtPrevCodeLeaf(from); ok {
		return l
	}
	return from
}

func (s *indentState) startPrev(st startCtx) NodeID { return s.prevCodeLeafOf(s.start(st)) }

func (s *indentState) activateTop() {
	if len(s.stack) > 0 {
		s.stack[len(s.stack)-1].activated = true
	}
}

func (s *indentState) beforeVisit(n NodeID) {
	t, ctx := s.t, s.ctx
	if n == 0 {
		if ws, ok := t.KtNextLeaf(n); ok && t.IsWhiteSpaceWithoutNewline(ws) {
			ctx.emitFix(n, t.Start(n), "Unexpected indentation", func() []Edit { return []Edit{removeEdit(t, ws)} })
		}
		s.start(newStart(n).withChild(iEmpty).withActivated())
	}
	k := t.Kind(n)
	parent, hasParent := t.ParentOK(n)
	nextCode := func() (Kind, bool) { c, ok := t.NextCodeSibling(n); return kindOf(t, c, ok) }
	switch {
	case k == WHITE_SPACE:
		if t.TextContains(n, '\n') {
			s.activateTop()
			s.visitNewLineIndentation(n)
		}
	case k == CONTEXT_PARAMETER_LIST || k == LONG_STRING_TEMPLATE_ENTRY || k == STRING_TEMPLATE || k == VALUE_ARGUMENT_LIST:
		s.start(newStart(n).withLast(iEmpty))
	case k == SUPER_TYPE_LIST && !s.isPrecededByComment(n):
		s.visitSuperTypeList(n, false)
	case k.IsComment() && func() bool { nk, ok := nextCode(); return ok && nk == SUPER_TYPE_LIST }():
		s.visitSuperTypeList(n, true)
		if k == DOC_COMMENT {
			s.visitKdocWhitespace(n)
		}
	case k == VALUE_ARGUMENT:
		if s.official || s.style == styleAndroidStudio {
			s.start(newStart(n).withLast(iEmpty))
		}
	case k == SECONDARY_CONSTRUCTOR:
		s.visitSecondaryConstructor(n)
	case k == PARENTHESIZED:
		if s.official {
			s.start(newStart(n).withLast(iEmpty))
		} else {
			gp, ok := NodeID(0), false
			if hasParent {
				gp, ok = t.ParentOK(parent)
			}
			if !isKindOK(t, gp, ok, IF) {
				s.start(newStart(n))
			}
		}
	case k == TYPE_ARGUMENT_LIST || k == TYPE_PARAMETER_LIST:
		if s.official {
			s.start(newStart(n).withLast(iEmpty))
		} else {
			s.start(newStart(n))
		}
	case k == BINARY_WITH_TYPE || k == USER_TYPE || k == IS_EXPRESSION || k == PREFIX_EXPRESSION || k == POSTFIX_EXPRESSION:
		s.start(newStart(n))
	case k == DELEGATED_SUPER_TYPE_ENTRY || k == ANNOTATED_EXPRESSION || k == TYPE_REFERENCE:
		s.start(newStart(n).withChild(iEmpty))
	case k == IF:
		s.visitIf(n)
	case k == LBRACE:
		s.visitLbrace(n)
	case k == VALUE_PARAMETER_LIST && !isKindOK(t, parent, hasParent, FUNCTION_LITERAL):
		s.start(newStart(n).withLast(iEmpty))
	case k == LPAR && func() bool { nk, ok := nextCode(); return ok && nk == CONDITION }():
		s.visitLparBeforeCondition(n)
	case k == VALUE_PARAMETER:
		s.visitValueParameter(n)
	case k == FUN:
		s.visitFun(n)
	case k == CLASS:
		s.visitClass(n)
	case k == OBJECT_DECLARATION:
		s.visitObjectDeclaration(n)
	case k == BINARY_EXPRESSION:
		s.visitBinaryExpression(n)
	case k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION:
		s.visitChainableExpression(n, k)
	case k == IDENTIFIER && isKindOK(t, parent, hasParent, PROPERTY):
		s.start(newStart(n).withTo(lastNode(t, parent)))
	case k == LITERAL_STRING_TEMPLATE_ENTRY && func() bool { nk, ok := nextCode(); return ok && nk == CLOSING_QUOTE }():
		if hasParent {
			s.visitClosingQuotes(n, parent)
		}
	case k == WHEN:
		s.visitWhen(n)
	case k == WHEN_ENTRY:
		s.visitWhenEntry(n)
	case k == WHERE_KEYWORD && func() bool { nk, ok := nextCode(); return ok && nk == TYPE_CONSTRAINT_LIST }():
		s.visitWhereKeyword(n)
	case k == DOC_COMMENT:
		s.start(newStart(n).withChild(iSpaces(kdocContinuationIndent)))
		s.visitKdocWhitespace(n)
	case k == PROPERTY_ACCESSOR || k == TYPEALIAS:
		s.visitPropertyAccessor(n)
	case k == FOR || k == WHILE:
		s.visitConditionalLoop(n)
	case k == LBRACKET:
		s.visitLbracket(n)
	case k == NULLABLE_TYPE:
		s.visitNullableType(n)
	case k == DESTRUCTURING_DECLARATION:
		s.visitDestructuringDeclaration(n)
	case k == TRY:
		s.visitTryCatchFinally(n)
	}
}

func (s *indentState) afterVisit(n NodeID) {
	for len(s.stack) > 0 {
		top := s.stack[len(s.stack)-1]
		if !s.t.Contains(n, top.to) {
			break
		}
		s.arena = s.arena[:top.arenaMark]
		s.stack = s.stack[:len(s.stack)-1]
	}
}

func (s *indentState) isPrecededByComment(n NodeID) bool {
	t := s.t
	for c, ok := prevSiblingFast(t, n); ok; c, ok = prevSiblingFast(t, c) {
		if !t.IsWhiteSpace(c) {
			return t.IsPartOfComment(c)
		}
	}
	return false
}

func (s *indentState) visitSuperTypeList(n NodeID, isComment bool) {
	if !s.official {
		return
	}
	t := s.t
	stl, ok := n, true
	if isComment {
		stl, ok = t.KtNextCodeLeaf(n)
	}
	if !ok {
		return
	}
	class, ok := t.ParentOK(stl)
	if !ok || t.Kind(class) != CLASS {
		return
	}
	if pc, ok := t.FindChild(class, PRIMARY_CONSTRUCTOR); ok && t.TextContains(pc, '\n') {
		s.start(newStart(n).withActivated())
	}
}

func (s *indentState) visitSecondaryConstructor(n NodeID) {
	t := s.t
	call, ok := t.FindChild(n, CONSTRUCTOR_DELEGATION_CALL)
	if !ok {
		return
	}
	from := s.skipLeadingWhitespaceCommentsAndAnnotations(n)
	nextTo := s.startPrev(newStart(call))
	if nl, ok := t.KtNextLeaf(n); !ok || from != nl {
		s.start(newStart(n).withTo(nextTo).withChild(iEmpty))
	}
}

func (s *indentState) visitIf(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if from, ok := t.FindChild(n, ELSE); ok {
		nextTo = s.startPrev(newStart(from).withTo(nextTo))
	}
	if th, ok := t.FindChild(n, THEN); ok {
		if after, ok := t.KtNextLeaf(lastNode(t, th)); ok {
			nextTo = s.startPrev(newStart(after).withTo(nextTo).withChild(iEmpty))
		}
	}
	if rp, ok := t.FindChild(n, RPAR); ok {
		if after, ok := t.KtNextCodeLeaf(rp); ok {
			nextTo = s.startPrev(newStart(after).withTo(nextTo))
		}
	}
	s.start(newStart(n).withTo(nextTo).withLast(iEmpty))
}

func (s *indentState) visitLbrace(n NodeID) {
	t := s.t
	rb, ok := t.NextSiblingMatching(n, func(x NodeID) bool { return t.Kind(x) == RBRACE })
	if !ok {
		return
	}
	s.start(newStart(n).withTo(rb).withFirst(iEmpty).withLast(iEmpty))
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == FUNCTION_LITERAL {
		if arrow, ok := t.FindChild(p, ARROW); ok {
			s.start(newStart(arrow).withTo(rb).withLast(iEmpty))
			child := s.functionLiteralParametersIndent(arrow)
			to := s.prevCodeLeafOf(arrow)
			s.start(newStart(n).withTo(to).withChild(child))
		}
	}
}

func (s *indentState) functionLiteralParametersIndent(arrow NodeID) ind {
	t := s.t
	precededByNewline := false
	if fl, ok := t.AncestorOfKind(arrow, FUNCTION_LITERAL); ok {
		if vpl, ok := t.FindChild(fl, VALUE_PARAMETER_LIST); ok {
			_, precededByNewline = t.PrevSiblingMatching(vpl, func(x NodeID) bool { return t.TextContains(x, '\n') })
		}
	}
	if precededByNewline {
		if s.official {
			return iOne
		}
		return iTwo
	}
	if t.IsPartOf(arrow, CALL_EXPRESSION) {
		if p, ok := t.ParentOK(arrow); ok {
			length := 0
			t.LeavesBefore(p, func(l NodeID) bool {
				if t.IsWhiteSpaceWithNewline(l) {
					return false
				}
				length += UTF16Len(t.Str(l))
				return true
			})
			return iSpaces(uint32(length + 2))
		}
	}
	return iTwo
}

func (s *indentState) visitLparBeforeCondition(n NodeID) {
	t := s.t
	from, ok1 := t.KtNextLeaf(n)
	cond, ok2 := t.NextCodeSibling(n)
	if !ok1 || !ok2 {
		return
	}
	s.start(newStart(from).withTo(lastNode(t, cond)).withNode(nodeCurrentPlusOne).withChild(iEmpty))
}

func (s *indentState) visitValueParameter(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if eq, ok := t.FindChild(n, EQ); ok {
		nextTo = s.startPrev(newStart(eq).withTo(nextTo))
	}
	if s.official {
		if colon, ok := t.FindChild(n, COLON); ok {
			nextTo = s.startPrev(newStart(colon).withTo(nextTo))
		}
	}
	from := s.skipLeadingWhitespaceCommentsAndAnnotations(n)
	first := false
	if p, ok := t.ParentOK(n); ok {
		if f, ok := t.FindChild(p, VALUE_PARAMETER); ok && f == n {
			first = true
		}
	}
	fc, hasFc := t.FirstChild(n)
	if (!hasFc || from != fc) && first {
		if _, nl := t.PrevSiblingMatching(n, t.IsWhiteSpaceWithNewline); !nl {
			s.start(newStart(from).withTo(nextTo))
			return
		}
	}
	s.start(newStart(n).withTo(nextTo).withChild(iEmpty))
}

func (s *indentState) visitFun(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	eqOrBlock, ok := t.FindChild(n, EQ)
	if !ok {
		eqOrBlock, ok = t.FindChild(n, BLOCK)
	}
	if ok {
		nextTo = s.startPrev(newStart(eqOrBlock).withTo(nextTo))
	}
	if wk, ok := t.FindChild(n, WHERE_KEYWORD); ok {
		if tcl, ok := t.NextCodeSibling(wk); ok && t.Kind(tcl) == TYPE_CONSTRAINT_LIST {
			column := t.KtColumn(wk)
			nodeIndent := len(t.KtIndentWithoutNewline(n))
			spaces := max(column-1-nodeIndent, 0)
			nextTo = s.startPrev(newStart(s.precedingLeadingCommentsAndWhitespaces(wk)).withTo(lastNode(t, tcl)).withChild(iSpaces(uint32(spaces))))
		}
	}
	if tr, ok := t.FindChild(n, TYPE_REFERENCE); ok {
		nextTo = s.startPrev(newStart(s.precedingLeadingCommentsAndWhitespaces(tr)).withTo(nextTo))
	}
	s.start(newStart(n).withTo(nextTo).withChild(iEmpty))
}

func (s *indentState) visitClass(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if wk, ok := t.FindChild(n, WHERE_KEYWORD); ok {
		if tcl, ok := t.NextCodeSibling(wk); ok && t.Kind(tcl) == TYPE_CONSTRAINT_LIST {
			nextTo = s.startPrev(newStart(s.precedingLeadingCommentsAndWhitespaces(wk)).withTo(lastNode(t, tcl)))
		}
	}
	pc, hasPc := t.FindChild(n, PRIMARY_CONSTRUCTOR)
	ctorKeyword := false
	if hasPc {
		_, ctorKeyword = t.FindChild(pc, CONSTRUCTOR_KEYWORD)
	}
	if hasPc && s.official && ctorKeyword {
		nextTo = s.startPrev(newStart(s.precedingLeadingCommentsAndWhitespaces(pc)).withTo(nextTo))
	} else if stl, ok := t.FindChild(n, SUPER_TYPE_LIST); ok {
		nextTo = s.startPrev(newStart(s.precedingLeadingCommentsAndWhitespaces(stl)).withTo(lastNode(t, stl)))
	}
	s.start(newStart(n).withTo(nextTo).withChild(iEmpty))
}

func (s *indentState) visitObjectDeclaration(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if stl, ok := t.FindChild(n, SUPER_TYPE_LIST); ok {
		nextTo = s.startPrev(newStart(s.precedingLeadingCommentsAndWhitespaces(stl)).withTo(lastNode(t, stl)))
	}
	s.start(newStart(n).withTo(nextTo).withChild(iEmpty))
}

func (s *indentState) visitBinaryExpression(n NodeID) {
	t := s.t
	if s.isPartOfBinaryExpressionWrappedInCondition(n) {
		var cond indentContext
		found := false
		for i := len(s.stack) - 1; i >= 0; i-- {
			if t.Kind(s.stack[i].from) != BINARY_EXPRESSION {
				cond, found = s.stack[i], true
				break
			}
		}
		if op, ok := t.FindChild(n, OPERATION_REFERENCE); ok && found {
			st := newStart(op).withTo(lastNode(t, n)).withChild(iCopy(cond.childIndent))
			st.node, st.nodeCopy = nodeCopy, cond.nodeIndent
			s.start(st)
		}
		if fc, ok := t.FirstChild(n); ok {
			s.start(newStart(fc))
		}
		return
	}
	elvis := false
	if op, ok := t.FindChild(n, OPERATION_REFERENCE); ok {
		if c, ok := t.FirstChild(op); ok && t.Kind(c) == ELVIS {
			elvis = true
		}
	}
	if parentKind(t, n) != BINARY_EXPRESSION || elvis {
		s.start(newStart(n))
	}
}

func (s *indentState) isPartOfBinaryExpressionWrappedInCondition(n NodeID) bool {
	t := s.t
	var last Kind
	has := false
	for p := range ancestors(t, n) {
		k := t.Kind(p)
		if k != BINARY_EXPRESSION && k != CONDITION {
			break
		}
		last, has = k, true
	}
	return has && last == CONDITION
}

func (s *indentState) visitChainableExpression(n NodeID, k Kind) {
	t := s.t
	parent, hasParent := t.ParentOK(n)
	gp, hasGp := NodeID(0), false
	if hasParent {
		gp, hasGp = t.ParentOK(parent)
	}
	switch {
	case s.official && k == DOT_QUALIFIED_EXPRESSION && isKindOK(t, parent, hasParent, ARRAY_ACCESS_EXPRESSION) && isKindOK(t, gp, hasGp, CALL_EXPRESSION):
		s.start(newStart(parent).withTo(lastNode(t, gp)))
	case s.isElvisOperator(prevCodeSiblingFast(t, n)):
		s.start(newStart(n))
	case hasParent && (t.Kind(parent) == DOT_QUALIFIED_EXPRESSION || t.Kind(parent) == SAFE_ACCESS_EXPRESSION):
	default:
		s.start(newStart(n))
	}
}

func (s *indentState) isElvisOperator(n NodeID, ok bool) bool {
	t := s.t
	if !ok || t.Kind(n) != OPERATION_REFERENCE {
		return false
	}
	c, ok := t.FirstChild(n)
	return ok && t.Kind(c) == ELVIS
}

func (s *indentState) visitWhen(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if lpar, ok := t.FindChild(n, LPAR); ok {
		rpar, ok := t.FindChild(n, RPAR)
		if !ok {
			rpar = nextTo
		}
		nextTo = s.startPrev(newStart(lpar).withTo(rpar).withLast(iEmpty))
	}
	s.start(newStart(n).withTo(nextTo))
}

func (s *indentState) visitWhenEntry(n NodeID) {
	t := s.t
	arrow, ok := t.FindChild(n, ARROW)
	if !ok {
		return
	}
	prev, hasPrev := t.PrevSiblingMatching(arrow, func(x NodeID) bool { return !t.IsPartOfComment(x) })
	last := lastNode(t, n)
	if hasPrev && s.arrowOnNewLine && t.IsWhiteSpaceWithNewline(prev) {
		if nc, ok := t.NextCodeSibling(arrow); ok && t.Kind(nc) == BLOCK && !s.official {
			s.start(newStart(prev).withTo(last).withFirst(iOne).withChild(iEmpty))
			return
		}
		if after, ok := t.KtNextLeaf(arrow); ok {
			s.start(newStart(after).withTo(last))
		}
		if before, ok := t.KtPrevLeaf(prev); ok {
			s.start(newStart(n).withTo(before).withChild(iEmpty))
		}
		return
	}
	if after, ok := t.KtNextLeaf(arrow); ok {
		s.start(newStart(after).withTo(last))
	}
	s.start(newStart(n).withTo(arrow).withChild(iEmpty))
}

func (s *indentState) visitWhereKeyword(n NodeID) {
	t := s.t
	if p, ok := t.KtPrevLeaf(n); ok && !t.IsWhiteSpaceWithNewline(p) && len(s.stack) > 0 && !s.stack[len(s.stack)-1].activated {
		s.activateTop()
	}
	if tcl, ok := t.NextCodeSibling(n); ok {
		s.start(newStart(n).withTo(lastNode(t, tcl)).withChild(iSpaces(typeConstraintContinuationIndent)))
	}
}

func (s *indentState) visitPropertyAccessor(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if eq, ok := t.FindChild(n, EQ); ok {
		nextTo = s.startPrev(newStart(eq).withTo(lastNode(t, n)))
	}
	s.start(newStart(n).withTo(nextTo).withChild(iEmpty))
}

func (s *indentState) visitConditionalLoop(n NodeID) {
	t := s.t
	if body, ok := t.FindChild(n, BODY); ok {
		if l, ok := t.KtNextCodeLeaf(body); !ok || t.Kind(l) != LBRACE {
			s.start(newStart(body).withTo(lastNode(t, n)))
		}
	}
	if cond, ok := t.FindChild(n, CONDITION); ok {
		s.start(newStart(cond))
	}
}

func (s *indentState) visitLbracket(n NodeID) {
	t := s.t
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) == ANNOTATION {
		return
	}
	if rb, ok := t.FindChild(p, RBRACKET); ok {
		s.start(newStart(n).withTo(rb).withFirst(iEmpty).withLast(iEmpty))
	}
}

func (s *indentState) visitNullableType(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if rp, ok := t.FindChild(n, RPAR); ok {
		nextTo = s.startPrev(newStart(rp).withTo(nextTo).withChild(iEmpty))
	}
	s.start(newStart(n).withTo(nextTo))
}

func (s *indentState) visitDestructuringDeclaration(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if eq, ok := t.FindChild(n, EQ); ok {
		nextTo = s.startPrev(newStart(eq).withTo(nextTo))
	}
	if _, ok := t.FindChild(n, RPAR); ok {
		s.start(newStart(n).withTo(nextTo).withLast(iEmpty))
	}
}

func (s *indentState) visitTryCatchFinally(n NodeID) {
	t := s.t
	nextTo := lastNode(t, n)
	if f, ok := t.FindChild(n, FINALLY); ok {
		nextTo = s.startPrev(newStart(f).withTo(nextTo).withChild(iEmpty))
	}
	if c, ok := t.FindChild(n, CATCH); ok {
		nextTo = s.startPrev(newStart(c).withTo(nextTo).withChild(iEmpty))
	}
	s.start(newStart(n).withTo(nextTo).withLast(iEmpty))
}

func (s *indentState) skipLeadingWhitespaceCommentsAndAnnotations(n NodeID) NodeID {
	t := s.t
	if ml, ok := t.FindChild(n, MODIFIER_LIST); ok {
		for c := range children(t, ml) {
			if t.IsCode(c) && t.Kind(c) != ANNOTATION_ENTRY {
				return c
			}
		}
		if c, ok := t.NextCodeSibling(ml); ok {
			return c
		}
	}
	for c := range children(t, n) {
		if t.IsCode(c) {
			return c
		}
	}
	return n
}

func (s *indentState) precedingLeadingCommentsAndWhitespaces(n NodeID) NodeID {
	t := s.t
	from := n
	for p, ok := t.KtPrevLeaf(from); ok && (t.IsWhiteSpace(p) || t.IsPartOfComment(p)); p, ok = t.KtPrevLeaf(from) {
		from = p
	}
	return from
}

func (s *indentState) visitNewLineIndentation(n NodeID) {
	t := s.t
	text := t.Str(n)
	next, hasNext := t.KtNextLeaf(n)
	if s.ignoreIndent(text, next, hasNext) || len(s.stack) == 0 {
		return
	}
	top := s.stack[len(s.stack)-1]
	fromFirst := t.FirstLeaf(top.from)
	adjusted := top.childIndent
	if n == fromFirst || (hasNext && next == fromFirst) {
		adjusted = top.firstChildIndent
	} else if n == top.to || (hasNext && next == top.to) {
		adjusted = top.lastChildIndent
	}
	indent := text[strings.LastIndexByte(text, '\n')+1:]
	s.checkIndent(n, t.End(n)-uint32(len(indent)), indent, "", top.nodeIndent, adjusted)
}

func (s *indentState) ignoreIndent(text string, next NodeID, hasNext bool) bool {
	t := s.t
	if !hasNext {
		return false
	}
	endsWithNewline := strings.HasSuffix(text, "\n")
	if endsWithNewline && t.Kind(next) == OPEN_QUOTE && t.Str(next) == `"""` {
		return true
	}
	if t.IsPartOfComment(next) {
		if endsWithNewline {
			return true
		}
		if t.Kind(next) == BLOCK_COMMENT && t.TextContains(next, '\n') {
			return true
		}
	}
	return false
}

func (s *indentState) visitKdocWhitespace(n NodeID) {
	t := s.t
	text := t.Str(n)
	base := t.Start(n)
	for i := 0; i < len(text); {
		if text[i] != '\n' {
			i++
			continue
		}
		j, lastNewline := i, i
		for j < len(text) && (text[j] == ' ' || text[j] == '\t' || text[j] == '\f' || text[j] == '\n' || text[j] == '\r') {
			if text[j] == '\n' {
				lastNewline = j
			}
			j++
		}
		indent := text[lastNewline+1 : j]
		i = j
		s.activateTop()
		if indent == "" || len(s.stack) == 0 {
			continue
		}
		top := s.stack[len(s.stack)-1]
		trailing := ""
		if j < len(text) && text[j] == '*' && strings.HasSuffix(indent, " ") {
			trailing = " "
		}
		s.checkIndent(n, base+uint32(lastNewline)+1, indent, trailing, top.nodeIndent, top.childIndent)
	}
}

func (s *indentState) checkIndent(n NodeID, offset uint32, indent, trailing string, nodeIndent, childIndent span) {
	ctx := s.ctx
	invalid := ""
	if !s.tab {
		if strings.IndexByte(indent, '\t') >= 0 {
			invalid = "Unexpected tab character(s)"
		}
	} else if strings.IndexByte(strings.TrimSuffix(indent, trailing), ' ') >= 0 {
		invalid = "Unexpected space character(s)"
	}
	a, b := s.spanBytes(nodeIndent), s.spanBytes(childIndent)
	matches := len(indent) == len(a)+len(b) && indent[:len(a)] == string(a) && indent[len(a):] == string(b)
	fix := func() []Edit {
		return []Edit{{Start: offset, End: offset + uint32(len(indent)), Replacement: string(a) + string(b)}}
	}
	if invalid != "" {
		if matches {
			ctx.emitFix(n, offset, invalid, fix)
		} else {
			ctx.emit(n, offset, invalid)
		}
	}
	if !matches {
		expected := string(a) + string(b)
		ctx.emitFix(n, offset, "Unexpected indentation ("+strconv.Itoa(len(indent))+") (should be "+strconv.Itoa(len(a)+len(b))+")", func() []Edit {
			return []Edit{{Start: offset, End: offset + uint32(len(indent)), Replacement: expected}}
		})
	}
}

func (s *indentState) visitClosingQuotes(entry, tmpl NodeID) {
	t, ctx := s.t, s.ctx
	if t.Kind(tmpl) != STRING_TEMPLATE {
		return
	}
	followed := func(name string) bool {
		x, ok := t.NextSiblingMatching(tmpl, func(x NodeID) bool { return t.Kind(x) != DOT })
		return ok && t.Kind(x) == CALL_EXPRESSION && t.Str(x) == name
	}
	if !followed("trimIndent()") && !followed("trimMargin()") {
		return
	}
	multi := false
	for c := range children(t, tmpl) {
		if t.Kind(c) == LITERAL_STRING_TEMPLATE_ENTRY && t.Str(c) == "\n" {
			multi = true
			break
		}
	}
	if !multi {
		return
	}
	if indentMixedIndentationCharacters(t.Str(tmpl)) {
		ctx.emit(entry, t.Start(tmpl), "Indentation of multiline string should not contain both tab(s) and space(s)")
		return
	}
	prev, hasPrev := t.KtPrevLeaf(tmpl)
	var expected string
	if s.official && (s.rawStringReturnInBlock(tmpl) || s.rawStringFunctionBodyExpression(tmpl)) {
		expected = t.KtIndentWithoutNewline(tmpl) + s.indent
	} else if hasPrev && t.Str(prev) == "\n" {
		expected = ""
	} else {
		a, b := s.currentIndent()
		expected = string(s.spanBytes(a)) + string(s.spanBytes(b))
	}
	for c := range children(t, tmpl) {
		before := t.Kind(c) == CLOSING_QUOTE
		if !before && strings.TrimSpace(t.Str(c)) == "" {
			if nc, ok := t.NextCodeSibling(c); ok && t.Kind(nc) == CLOSING_QUOTE {
				before = true
			}
		}
		if !before {
			continue
		}
		if p, ok := t.KtPrevLeaf(c); !ok || t.Str(p) != "\n" {
			continue
		}
		actualIndent, actualContent := indentSplitIndentAt(t.Str(c), -1)
		if actualIndent != expected {
			ctx.emitFix(entry, t.Start(c), "Unexpected indent of multiline string closing quotes", func() []Edit {
				if t.IsLeaf(c) {
					return []Edit{insertAt(t.Start(c), expected)}
				}
				return []Edit{replaceEdit(t, c, expected+actualContent)}
			})
		}
	}
}

func (s *indentState) rawStringFunctionBodyExpression(n NodeID) bool {
	t := s.t
	p, ok := t.KtPrevLeaf(n)
	if ok && t.IsWhiteSpace(p) && t.Str(p) != " " {
		return false
	}
	l, ok := t.KtPrevCodeLeaf(n)
	return ok && t.Kind(l) == EQ && parentKind(t, l) == FUN
}

func (s *indentState) rawStringReturnInBlock(n NodeID) bool {
	l, ok := s.t.KtPrevCodeLeaf(n)
	return ok && s.t.Kind(l) == RETURN_KEYWORD
}

// indentMixedIndentationCharacters is containsMixedIndentationCharacters of the
// StringTemplateIndenter (lines with quotes are skipped, not trimmed).
func indentMixedIndentationCharacters(text string) bool {
	var lines []string
	for _, l := range strings.Split(text, "\n") {
		if strings.HasPrefix(l, `"""`) || strings.HasSuffix(l, `"""`) || strings.TrimSpace(l) == "" {
			continue
		}
		lines = append(lines, l)
	}
	prefix := -1
	for _, l := range lines {
		n := 0
		for _, c := range l {
			if !isUnicodeWhiteSpace(c) {
				break
			}
			n++
		}
		if prefix < 0 || n < prefix {
			prefix = n
		}
	}
	prefix = max(prefix, 0)
	var first rune
	hasFirst := false
	for _, l := range lines {
		ind, _ := indentSplitIndentAt(l, prefix)
		for _, c := range ind {
			if !hasFirst {
				first, hasFirst = c, true
			} else if c != first {
				return true
			}
		}
	}
	return false
}

// indentSplitIndentAt is splitIndentAt(index) with index in chars (negative: unbounded).
func indentSplitIndentAt(s string, index int) (string, string) {
	if s == "\n" {
		return "", ""
	}
	n := 0
	for i, c := range s {
		if n == index || !isUnicodeWhiteSpace(c) {
			return s[:i], s[i:]
		}
		n++
	}
	return s, ""
}
