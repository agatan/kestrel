package lint

// ktlint rule Wrapping (see ktlint_rules1.go for the license).

import (
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	register("Wrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &wrappingRule{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg)}
		return ruleFunc(r.check), nil
	})
}

// matchingRtoken is MATCHING_RTOKEN_MAP.
func matchingRtoken(k Kind) (Kind, bool) {
	switch k {
	case LPAR:
		return RPAR, true
	case LBRACE:
		return RBRACE, true
	case LBRACKET:
		return RBRACKET, true
	case LT:
		return GT, true
	}
	return 0, false
}

type wrappingRule struct {
	ic     *indentConfig
	maxLen int
}

func (r *wrappingRule) check(ctx *FileContext) {
	for _, n := range ctx.Nodes(BLOCK) {
		r.beforeVisitBlock(ctx, n)
		r.afterVisitBlock(ctx, n)
	}
	for _, k := range []Kind{LPAR, LBRACKET} {
		for _, n := range ctx.Nodes(k) {
			r.rearrangeBlock(ctx, n)
		}
	}
	for _, n := range ctx.Nodes(SUPER_TYPE_LIST) {
		r.rearrangeSuperTypeList(ctx, n)
	}
	for _, k := range []Kind{VALUE_PARAMETER_LIST, VALUE_ARGUMENT_LIST} {
		for _, n := range ctx.Nodes(k) {
			r.rearrangeValueList(ctx, n)
		}
	}
	for _, k := range []Kind{TYPE_ARGUMENT_LIST, TYPE_PARAMETER_LIST} {
		for _, n := range ctx.Nodes(k) {
			r.rearrangeTypeArgumentList(ctx, n)
		}
	}
	for _, n := range ctx.Nodes(ARROW) {
		r.rearrangeArrow(ctx, n)
	}
	for _, n := range ctx.Nodes(CLOSING_QUOTE) {
		wrappingClosingQuote(ctx, n)
	}
}

func wrapPrecededByNewline(t *Tree, n NodeID) bool {
	l, ok := t.KtPrevLeaf(n)
	return ok && t.IsWhiteSpaceWithNewline(l)
}

func wrapStartOfBlock(t *Tree, n NodeID) (NodeID, bool) {
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == FUNCTION_LITERAL {
		return t.FindChild(p, LBRACE)
	}
	first := t.FirstLeaf(n)
	if t.Kind(first) == LBRACE {
		return first, true
	}
	return t.PrevCodeSibling(first)
}

func wrapEndOfBlock(t *Tree, n NodeID) (NodeID, bool) {
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == FUNCTION_LITERAL {
		return t.FindChild(p, RBRACE)
	}
	last := t.LastLeaf(n)
	if t.Kind(last) == RBRACE {
		return last, true
	}
	return t.NextCodeSibling(last)
}

func (r *wrappingRule) beforeVisitBlock(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	lbrace, ok := wrapStartOfBlock(t, n)
	if !ok || t.Kind(lbrace) != LBRACE {
		return
	}
	if l, ok := t.KtNextLeaf(lbrace); ok && t.IsWhiteSpaceWithNewline(l) {
		return
	}
	eol := false
	t.LeavesAfter(lbrace, func(l NodeID) bool {
		if t.Kind(l) == EOL_COMMENT {
			eol = true
			return false
		}
		return t.IsWhiteSpaceWithoutNewline(l)
	})
	if eol {
		return
	}
	if parentKind(t, lbrace) == FUNCTION_LITERAL {
		if s, ok := t.NextCodeSibling(lbrace); ok && t.Kind(s) == VALUE_PARAMETER_LIST {
			return
		}
	}
	if t.IsPartOf(lbrace, LONG_STRING_TEMPLATE_ENTRY) {
		return
	}
	if t.Kind(t.FirstLeaf(n)) != EOL_COMMENT {
		if rb, ok := wrapEndOfBlock(t, n); ok && t.Kind(rb) == RBRACE && t.HasNewlineInClosedRange(lbrace, rb) {
			r.requireNewlineAfter(ctx, n, lbrace, "", false)
		}
	}
	if r.maxLen != maxLineLengthOff {
		length := 0
		t.LeavesBefore(n, func(l NodeID) bool {
			if t.IsWhiteSpaceWithNewline(l) {
				return false
			}
			length += UTF16Len(t.Str(l))
			return true
		})
		t.LeavesForwardsIncludingSelf(t.FirstLeaf(n), func(l NodeID) bool {
			if t.IsWhiteSpaceWithNewline(l) {
				return false
			}
			length += UTF16Len(t.Str(l))
			return true
		})
		if length > r.maxLen {
			r.requireNewlineAfter(ctx, n, lbrace, "", false)
		}
	}
}

func (r *wrappingRule) afterVisitBlock(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	lbrace, ok := wrapStartOfBlock(t, n)
	if !ok || t.Kind(lbrace) != LBRACE {
		return
	}
	rb, ok := wrapEndOfBlock(t, n)
	if !ok || t.Kind(rb) != RBRACE || wrapPrecededByNewline(t, rb) {
		return
	}
	if t.HasNewlineInClosedRange(lbrace, rb) {
		r.requireNewlineBefore(ctx, n, rb, r.ic.parentIndentOf(t, n))
	}
}

func wrapHasLineBreak(t *Tree, n NodeID, ignore ...Kind) bool {
	if t.IsWhiteSpaceWithNewline(n) {
		return true
	}
	if len(ignore) == 0 {
		return t.TextContains(n, '\n')
	}
	isIgnored := func(k Kind) bool {
		for _, i := range ignore {
			if i == k {
				return true
			}
		}
		return false
	}
	if isIgnored(t.Kind(n)) {
		return false
	}
	for c := range children(t, n) {
		if t.TextContains(c, '\n') && !isIgnored(t.Kind(c)) {
			return true
		}
	}
	return false
}

func (r *wrappingRule) rearrangeBlock(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	closingKind, ok := matchingRtoken(t.Kind(n))
	if !ok {
		return
	}
	newlineInBetween, paramListInBetween := false, false
	args := 0
	var firstArg NodeID
	var closing NodeID
	found := false
	for it, ok := t.NextSibling(n); ok; it, ok = t.NextSibling(it) {
		isArg := t.Kind(it) == VALUE_ARGUMENT
		if isArg {
			newlineInBetween = newlineInBetween || wrapHasLineBreak(t, it, LAMBDA_EXPRESSION, FUN)
		} else {
			newlineInBetween = newlineInBetween || wrapHasLineBreak(t, it)
		}
		paramListInBetween = paramListInBetween || t.Kind(it) == VALUE_PARAMETER_LIST
		if isArg {
			args++
			firstArg = it
		}
		if t.Kind(it) == closingKind {
			closing, found = it, true
			break
		}
	}
	if !found {
		return
	}
	if !newlineInBetween || (t.Kind(n) == LBRACE && paramListInBetween) {
		return
	}
	if args == 1 {
		if c, ok := t.FirstChild(firstArg); ok && (t.Kind(c) == OBJECT_LITERAL || t.Kind(c) == LAMBDA_EXPRESSION) {
			return
		}
	}
	if wrapPartOfForLoopCondition(t, n) {
		return
	}
	afterNewline := false
	if l, ok := t.KtNextCodeLeaf(n); ok {
		if a, ok := t.KtPrevLeafMatching(l, func(p NodeID) bool {
			return !t.IsPartOfComment(p) && !t.IsWhiteSpaceWithoutNewline(p) && t.TextLen(p) > 0
		}); ok && t.IsWhiteSpaceWithNewline(a) {
			afterNewline = true
		}
	}
	if !afterNewline {
		if s, ok := t.NextSibling(n); !ok || t.Kind(s) != CONDITION {
			r.requireNewlineAfter(ctx, n, n, "", false)
		}
	}
	if !wrapPrecededByNewline(t, closing) {
		r.requireNewlineBefore(ctx, n, closing, r.ic.parentIndentOf(t, n))
	}
}

func wrapPartOfForLoopCondition(t *Tree, n NodeID) bool {
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) != FOR {
		return false
	}
	lpar := n
	if t.Kind(n) != LPAR {
		if lpar, ok = t.FindChild(p, LPAR); !ok {
			return false
		}
	}
	for c, ok := lpar, true; ok && t.Kind(c) != RPAR; c, ok = t.NextSibling(c) {
		if t.IsWhiteSpaceWithNewline(c) {
			return false
		}
	}
	return true
}

func (r *wrappingRule) rearrangeSuperTypeList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	if !t.TextContains(n, '\n') {
		return
	}
	entries := 0
	var lastKind Kind
	hasLast := false
	allButLastPlain := true
	for c := range children(t, n) {
		k := t.Kind(c)
		if k == SUPER_TYPE_ENTRY || k == SUPER_TYPE_CALL_ENTRY || k == DELEGATED_SUPER_TYPE_ENTRY {
			if hasLast {
				allButLastPlain = allButLastPlain && lastKind == SUPER_TYPE_ENTRY
			}
			lastKind, hasLast = k, true
			entries++
		}
	}
	if entries <= 1 || (allButLastPlain && hasLast && lastKind == SUPER_TYPE_CALL_ENTRY) {
		return
	}
	if !wrapPrecededByNewline(t, n) {
		if colon, ok := t.KtPrevCodeLeaf(n); ok && !wrapPrecededByNewline(t, colon) {
			if p, ok := t.KtPrevCodeLeaf(colon); !ok || t.Kind(p) != RPAR || !wrapPrecededByNewline(t, p) {
				r.requireNewlineAfter(ctx, n, colon, "", false)
			}
		}
	}
	for c := range children(t, n) {
		if t.Kind(c) != COMMA {
			continue
		}
		if s, ok := t.NextSibling(c); ok && t.IsWhiteSpaceWithNewline(s) {
			continue
		}
		if l, ok := t.KtNextLeafMatching(c, func(l NodeID) bool { return !t.IsWhiteSpaceWithoutNewline(l) }); ok && t.IsPartOfComment(l) {
			continue
		}
		r.requireNewlineAfter(ctx, n, c, t.KtIndent(n), true)
	}
}

func (r *wrappingRule) rearrangeValueList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	var prevNonWS NodeID
	hasPrev := false
	for c := range children(t, n) {
		prev, prevOK := prevNonWS, hasPrev
		if !t.IsWhiteSpace(c) {
			prevNonWS, hasPrev = c, true
		}
		lb := false
		switch t.Kind(c) {
		case VALUE_ARGUMENT:
			lb = wrapHasLineBreak(t, c, LAMBDA_EXPRESSION, FUN)
		case VALUE_PARAMETER, ANNOTATION:
			lb = wrapHasLineBreak(t, c)
		}
		if !lb {
			continue
		}
		if prevOK && t.Kind(prev) == COMMA {
			if s, ok := t.NextSibling(prev); !ok || !t.IsWhiteSpaceWithNewline(s) {
				r.requireNewlineAfter(ctx, n, prev, "", false)
			}
		}
		next, ok := t.NextSiblingMatching(c, func(s NodeID) bool { return !t.IsWhiteSpace(s) })
		if !ok || t.Kind(next) != COMMA {
			continue
		}
		destructuringLast := false
		if t.Kind(c) == VALUE_PARAMETER {
			if _, more := t.NextSiblingMatching(c, func(s NodeID) bool { return t.Kind(s) == VALUE_PARAMETER }); !more {
				if f, ok := t.FirstChild(c); ok && t.Kind(f) == DESTRUCTURING_DECLARATION {
					destructuringLast = true
				}
			}
		}
		if destructuringLast {
			continue
		}
		afterComma, ok := t.NextSibling(next)
		if ok && t.IsWhiteSpaceWithNewline(afterComma) {
			continue
		}
		if ok {
			if s, ok := t.NextSibling(afterComma); ok && t.IsPartOfComment(s) {
				continue
			}
		}
		r.requireNewlineAfter(ctx, n, next, "", false)
	}
}

func (r *wrappingRule) rearrangeTypeArgumentList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	if !t.TextContains(n, '\n') {
		return
	}
	var prev NodeID
	hasPrev := false
	for c := range children(t, n) {
		p, pOK := prev, hasPrev
		if !t.IsPartOfComment(c) {
			prev, hasPrev = c, true
		}
		switch t.Kind(c) {
		case TYPE_PROJECTION, TYPE_PARAMETER:
			if pOK && (t.Kind(p) == LT || t.IsWhiteSpaceWithoutNewline(p)) {
				ctx.emitFix(n, t.Start(c), "A newline was expected before '"+t.Str(c)+"'", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, c, r.ic.siblingIndentOf(t, n))}
				})
			}
		case GT:
			if !pOK || !t.IsWhiteSpaceWithNewline(p) {
				ctx.emitFix(n, t.Start(c), "A newline was expected before '"+t.Str(c)+"'", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, c, r.ic.siblingIndentOf(t, n))}
				})
			}
			return
		}
	}
}

var ltokenSet = NewKindSet(LPAR, LBRACE, LBRACKET, LT)

func wrapMustBeFollowedByNewline(t *Tree, n NodeID) bool {
	ncs, hasNcs := t.NextCodeSibling(n)
	l, ok := NodeID(0), false
	if hasNcs {
		if nl, ok2 := t.KtNextLeafMatching(ncs, t.IsWhiteSpaceWithNewline); ok2 {
			l, ok = t.KtPrevCodeLeaf(nl)
		}
	}
	if ok && !ltokenSet.Contains(t.Kind(l)) {
		l, ok = t.KtPrevLeafMatching(l, func(p NodeID) bool { return ltokenSet.Contains(t.Kind(p)) || p == n })
	}
	if ok {
		if rk, isL := matchingRtoken(t.Kind(l)); isL {
			rt, ok := t.NextSiblingMatching(l, func(s NodeID) bool { return t.Kind(s) == rk })
			if !ok {
				return false
			}
			rp, rok := t.ParentOK(rt)
			lp, lok := t.ParentOK(l)
			return rok == lok && rp == lp
		}
	}
	return hasNcs && !t.TextContains(ncs, '\n')
}

func (r *wrappingRule) rearrangeArrow(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	p, ok := t.ParentOK(n)
	if !ok {
		return
	}
	pk := t.Kind(p)
	if (pk != FUNCTION_LITERAL && pk != WHEN_ENTRY) || !t.TextContains(p, '\n') ||
		(pk == WHEN_ENTRY && wrapMustBeFollowedByNewline(t, n)) || (pk == WHEN_ENTRY && wrapPrecededByNewline(t, n)) {
		return
	}
	newline := false
	if l, ok := t.KtNextCodeLeaf(n); ok {
		if pl, ok := t.KtPrevLeaf(l); ok && t.IsWhiteSpaceWithNewline(pl) {
			newline = true
		}
	}
	if !newline {
		r.requireNewlineAfter(ctx, n, n, "", false)
	}
	rb, ok := t.NextSiblingMatching(n, func(s NodeID) bool { return t.Kind(s) == RBRACE })
	if !ok {
		return
	}
	if !wrapPrecededByNewline(t, rb) {
		r.requireNewlineBefore(ctx, n, rb, t.KtIndent(n))
	}
}

func (r *wrappingRule) requireNewlineBefore(ctx *FileContext, visited, n NodeID, indent string) {
	t := ctx.Tree
	ctx.emitFix(visited, offsetBefore(t, n), `Missing newline before "`+t.Str(n)+`"`, func() []Edit {
		return []Edit{upsertWhitespaceBefore(t, n, indent)}
	})
}

func (r *wrappingRule) requireNewlineAfter(ctx *FileContext, visited, n NodeID, indent string, hasIndent bool) {
	t := ctx.Tree
	ctx.emitFix(visited, t.Start(n)+1, `Missing newline after "`+t.Str(n)+`"`, func() []Edit {
		if !hasIndent {
			indent = r.ic.childIndentOf(t, n)
		}
		return []Edit{upsertWhitespaceAfter(t, n, indent)}
	})
}

func wrappingClosingQuote(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	tmpl, ok := t.ParentOK(n)
	if !ok || t.Kind(tmpl) != STRING_TEMPLATE {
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
	s, ok := t.NextSiblingMatching(tmpl, func(s NodeID) bool { return t.Kind(s) != DOT })
	if !ok || t.Kind(s) != CALL_EXPRESSION || (t.Str(s) != "trimIndent()" && t.Str(s) != "trimMargin()") {
		return
	}
	prev, ok := t.PrevSibling(n)
	if !ok || strings.TrimFunc(t.Str(prev), isUnicodeWhiteSpace) == "" {
		return
	}
	ctx.emitFix(n, t.Start(n), `Missing newline before """`, func() []Edit { return []Edit{insertAt(t.Start(n), "\n")} })
}
