package lint

// ktlint rules: TrailingCommaOnDeclarationSite, ChainMethodContinuation (see ktlint_rules1.go for the license).

import (
	"math"
	"strconv"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("TrailingCommaOnDeclarationSite", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &trailingCommaDecl{allow: boolWithAndroidVariant(cfg, "useTrailingCommaOnDeclarationSite", true, false)}
		return ruleFunc(r.check), nil
	})
	register("ChainMethodContinuation", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		// ktlint's `unset` (no forced wrapping) is accepted as well.
		force := int64(4)
		switch v := cfg.String("forceMultilineWhenChainOperatorCountGreaterOrEqualThan", "4"); v {
		case "unset":
			force = 0
		default:
			if n, err := strconv.ParseInt(strings.TrimSpace(v), 10, 64); err == nil {
				force = n
			}
		}
		count := math.MaxInt
		if force > 0 {
			count = int(force)
		}
		r := &chainMethodContinuation{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg), force: count}
		return ruleFunc(r.check), nil
	})
}

type trailingCommaDecl struct{ allow bool }

func lastChildOfKind(t *Tree, n NodeID, kind Kind) (NodeID, bool) {
	var r NodeID
	found := false
	for c := range children(t, n) {
		if t.Kind(c) == kind {
			r, found = c, true
		}
	}
	return r, found
}

func (r *trailingCommaDecl) check(ctx *FileContext) {
	t := ctx.Tree
	for _, n := range ctx.Nodes(CLASS) {
		r.visitClass(ctx, n)
	}
	for _, n := range ctx.Nodes(DESTRUCTURING_DECLARATION) {
		if i, ok := lastChildOfKind(t, n, RPAR); ok {
			r.report(ctx, n, i, r.allow)
		}
	}
	for _, n := range ctx.Nodes(FUNCTION_LITERAL) {
		if i, ok := lastChildOfKind(t, n, ARROW); ok {
			r.report(ctx, n, i, r.allow)
		}
	}
	for _, n := range ctx.Nodes(TYPE_PARAMETER_LIST) {
		if i, ok := t.FindChild(n, GT); ok {
			r.report(ctx, n, i, r.allow)
		}
	}
	for _, n := range ctx.Nodes(VALUE_PARAMETER_LIST) {
		if parentKind(t, n) == FUNCTION_LITERAL {
			continue
		}
		if i, ok := lastChildOfKind(t, n, RPAR); ok {
			r.report(ctx, n, i, r.allow)
		}
	}
	for _, n := range ctx.Nodes(WHEN_ENTRY) {
		if _, ok := t.FindChild(n, ELSE_KEYWORD); ok {
			continue
		}
		w, ok := t.ParentOK(n)
		if !ok {
			continue
		}
		if _, ok := t.FindChild(w, LPAR); !ok {
			continue
		}
		if i, ok := t.FindChild(n, ARROW); ok {
			r.report(ctx, n, i, r.allow)
		}
	}
}

func (r *trailingCommaDecl) visitClass(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	if !t.HasModifier(n, ENUM_KEYWORD) {
		return
	}
	body, ok := t.FindChild(n, CLASS_BODY)
	if !ok {
		return
	}
	entries := childrenOfKind(t, body, ENUM_ENTRY)
	if len(entries) == 0 {
		return
	}
	last := entries[len(entries)-1]
	semis := childrenOfKind(t, last, SEMICOLON)
	var after NodeID
	if len(semis) == 1 {
		after = semis[0]
	} else if after, ok = t.LastChild(body); !ok {
		return
	}
	if !r.allow && t.Kind(after) == RBRACE {
		r.report(ctx, n, after, false)
	} else if !(len(entries) >= 2 && t.NoNewlineInClosedRange(entries[len(entries)-2], last)) {
		r.report(ctx, n, after, r.allow)
	}
}

func trailingCommaDeclMultiline(t *Tree, n NodeID) bool {
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == FUNCTION_LITERAL {
		return trailingCommaDeclMultiline(t, p)
	}
	switch t.Kind(n) {
	case FUNCTION_LITERAL:
		p, ok1 := t.FindChild(n, VALUE_PARAMETER_LIST)
		a, ok2 := t.FindChild(n, ARROW)
		return ok1 && ok2 && t.HasNewlineInClosedRange(p, a)
	case WHEN_ENTRY:
		f, ok1 := t.FirstChild(n)
		a, ok2 := t.FindChild(n, ARROW)
		return ok1 && ok2 && t.HasNewlineInClosedRange(f, a)
	case DESTRUCTURING_DECLARATION:
		l, ok1 := t.FindChild(n, LPAR)
		rp, ok2 := t.FindChild(n, RPAR)
		return ok1 && ok2 && t.HasNewlineInClosedRange(l, rp)
	case VALUE_PARAMETER_LIST:
		if _, ok := t.FindChild(n, VALUE_PARAMETER); !ok {
			return false
		}
	}
	return t.TextContains(n, '\n')
}

func (r *trailingCommaDecl) report(ctx *FileContext, n, inspect NodeID, allowed bool) {
	t := ctx.Tree
	comma, hasComma := NodeID(0), false
	if p, ok := t.KtPrevLeaf(inspect); ok {
		c, ok := p, true
		if !t.IsCode(p) {
			c, ok = t.KtPrevCodeLeaf(p)
		}
		if ok && t.Kind(c) == COMMA {
			comma, hasComma = c, true
		}
	}
	text := t.Str(inspect)
	if t.Kind(n) == WHEN_ENTRY {
		if _, ok := t.FindChild(n, WHEN_ENTRY_GUARD); ok {
			return
		}
	}
	unnecessary := func() {
		ctx.emitFix(n, t.Start(comma), `Unnecessary trailing comma before "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, comma)} })
	}
	if !trailingCommaDeclMultiline(t, n) {
		if hasComma {
			unnecessary()
		}
		return
	}
	switch {
	case hasComma && allowed:
		entry, ok := t.ParentOK(inspect)
		if !ok || t.Kind(entry) != WHEN_ENTRY {
			return
		}
		a, ok := t.FindChild(entry, ARROW)
		if !ok {
			return
		}
		before, ok := t.KtPrevLeaf(a)
		if !ok {
			return
		}
		if !t.IsWhiteSpaceWithNewline(before) {
			ctx.emitFix(n, t.Start(comma), `Expected a newline between the trailing comma and  "`+text+`"`, func() []Edit {
				return []Edit{upsertWhitespaceAfter(t, before, t.KtIndent(entry))}
			})
		}
	case hasComma:
		unnecessary()
	case allowed:
		leafBeforeArrow, hasLeaf := NodeID(0), false
		if k := t.Kind(n); k == WHEN_ENTRY || k == FUNCTION_LITERAL {
			if a, ok := t.FindChild(n, ARROW); ok {
				leafBeforeArrow, hasLeaf = t.KtPrevLeaf(a)
			}
		}
		addNewline := hasLeaf && !t.IsWhiteSpaceWithNewline(leafBeforeArrow)
		prev, ok := t.KtPrevCodeLeaf(inspect)
		if !ok {
			return
		}
		msg := `Missing trailing comma before "` + text + `"`
		if addNewline {
			msg = `Missing trailing comma and newline before "` + text + `"`
		}
		ctx.emitFix(n, t.End(prev), msg, func() []Edit {
			var edits []Edit
			if parentKind(t, inspect) == ENUM_ENTRY {
				indent := ""
				hasIndent := false
				if p, ok := t.ParentOK(prev); ok {
					if l, ok := t.KtPrevLeaf(p); ok && t.IsWhiteSpace(l) {
						indent, hasIndent = t.Str(l), true
					}
				}
				if !hasIndent {
					indent = t.KtIndent(prev)
				}
				edits = append(edits, replaceEdit(t, inspect, ","))
				if e, ok := t.ParentOK(inspect); ok {
					edits = append(edits, insertAt(t.End(e), indent+";"))
				}
			} else {
				edits = append(edits, insertAt(t.End(prev), ","))
			}
			if addNewline {
				indent := "\n"
				if p, ok := t.ParentOK(prev); ok {
					indent = t.KtIndent(p)
				}
				if t.IsWhiteSpace(leafBeforeArrow) {
					edits = append(edits, replaceEdit(t, leafBeforeArrow, indent))
				} else {
					edits = append(edits, insertAt(t.End(prev), indent))
				}
			}
			return edits
		})
	}
}

type chainMethodContinuation struct {
	ic     *indentConfig
	maxLen int
	force  int
}

type chainedExpression struct {
	root                                                             NodeID
	ops                                                              []NodeID
	newlineBeforeFirst, newlineBetweenFirstAndLast, newlineAfterLast bool
}

func (c *chainedExpression) containsNewline() bool {
	return c != nil && (c.newlineBeforeFirst || c.newlineBetweenFirstAndLast || c.newlineAfterLast)
}

func precededByNewlineSibling(t *Tree, n NodeID) bool {
	_, ok := t.PrevSiblingMatching(n, t.IsWhiteSpaceWithNewline)
	return ok
}

func toChainedExpression(t *Tree, n NodeID) *chainedExpression {
	switch t.Kind(n) {
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		var op NodeID
		found := false
		for c := range children(t, n) {
			if k := t.Kind(c); k == DOT || k == SAFE_ACCESS {
				op, found = c, true
				break
			}
		}
		if !found {
			return nil
		}
		base := baseChainedExpression(t, n, op)
		switch {
		case len(base.ops) == 1:
			p, ok := t.PrevCodeSibling(op)
			base.newlineBeforeFirst = (ok && t.TextContains(p, '\n')) || precededByNewlineSibling(t, op)
			base.newlineBetweenFirstAndLast = false
		case len(base.ops) == 2 && !base.newlineBetweenFirstAndLast:
			base.newlineBetweenFirstAndLast = precededByNewlineSibling(t, base.ops[0])
		}
		return base
	case CALL_EXPRESSION, ARRAY_ACCESS_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION:
		var first *chainedExpression
		for c := range children(t, n) {
			if e := toChainedExpression(t, c); e != nil {
				if first != nil {
					return nil
				}
				first = e
			}
		}
		return first
	}
	return nil
}

func baseChainedExpression(t *Tree, root, op NodeID) *chainedExpression {
	var before, after *chainedExpression
	if p, ok := t.PrevCodeSibling(op); ok {
		before = toChainedExpression(t, p)
	}
	next, hasNext := t.NextCodeSibling(op)
	if hasNext {
		after = toChainedExpression(t, next)
	}
	_, nlSibling := t.NextSiblingMatching(op, t.IsWhiteSpaceWithNewline)
	newlineAfter := after.containsNewline() || (hasNext && t.TextContains(next, '\n')) || nlSibling
	var ops []NodeID
	if before != nil {
		ops = append(ops, before.ops...)
	}
	ops = append(ops, op)
	if after != nil {
		ops = append(ops, after.ops...)
	}
	return &chainedExpression{
		root:                       root,
		ops:                        ops,
		newlineBeforeFirst:         before != nil && before.newlineBeforeFirst,
		newlineBetweenFirstAndLast: (before != nil && (before.newlineBetweenFirstAndLast || before.newlineAfterLast)) || precededByNewlineSibling(t, op),
		newlineAfterLast:           newlineAfter,
	}
}

func (r *chainMethodContinuation) check(ctx *FileContext) {
	t := ctx.Tree
	for _, k := range []Kind{DOT, SAFE_ACCESS} {
		for _, op := range ctx.Nodes(k) {
			if pk := parentKind(t, op); pk != DOT_QUALIFIED_EXPRESSION && pk != SAFE_ACCESS_EXPRESSION {
				continue
			}
			cp, _ := t.ParentOK(op)
			for {
				p, ok := t.ParentOK(cp)
				if !ok {
					break
				}
				switch t.Kind(p) {
				case ARRAY_ACCESS_EXPRESSION, CALL_EXPRESSION, DOT_QUALIFIED_EXPRESSION, POSTFIX_EXPRESSION, PREFIX_EXPRESSION, SAFE_ACCESS_EXPRESSION:
					cp = p
					continue
				}
				break
			}
			chain := toChainedExpression(t, cp)
			if chain == nil || chain.ops[0] != op {
				continue
			}
			if pk := parentKind(t, chain.root); pk == IMPORT_DIRECTIVE || pk == PACKAGE_DIRECTIVE || pk == LONG_STRING_TEMPLATE_ENTRY {
				continue
			}
			r.fixBefore(ctx, chain)
			for _, o := range chain.ops {
				if c, ok := t.NextSiblingMatching(o, func(s NodeID) bool { return !t.IsWhiteSpace(s) }); ok && t.IsPartOfComment(c) {
					ctx.emit(op, t.Start(c), "No comment expected at this location in method chain")
				}
			}
			for _, o := range chain.ops {
				if ws, ok := t.KtNextLeaf(o); ok && t.IsWhiteSpaceWithNewline(ws) {
					ctx.emitFix(op, t.Start(ws)-1, "Unexpected newline after '"+t.Str(o)+"'", func() []Edit { return []Edit{removeEdit(t, ws)} })
				}
			}
		}
	}
}

func (r *chainMethodContinuation) wrapBefore(t *Tree, c *chainedExpression) bool {
	if c.newlineBetweenFirstAndLast {
		return true
	}
	if p, ok := t.PrevCodeSibling(c.ops[0]); ok && t.Kind(p) == STRING_TEMPLATE && !c.newlineAfterLast {
		return false
	}
	if !c.newlineBeforeFirst && !c.newlineAfterLast {
		return len(c.ops) >= r.force
	}
	return false
}

func (r *chainMethodContinuation) exceedsMaxLineLength(ctx *FileContext, c *chainedExpression) bool {
	t := ctx.Tree
	if parentKind(t, c.root) == BINARY_EXPRESSION {
		return false
	}
	last := c.ops[len(c.ops)-1]
	stop, hasStop := NodeID(0), false
	if n, ok := t.NextCodeSibling(last); ok && t.Kind(n) == CALL_EXPRESSION {
		if a, ok := t.FindChild(n, LAMBDA_ARGUMENT); ok {
			if l, ok := t.FindChild(a, LAMBDA_EXPRESSION); ok {
				if f, ok := t.FindChild(l, FUNCTION_LITERAL); ok {
					stop, hasStop = t.FindChild(f, LBRACE)
				}
			}
		}
	}
	if !hasStop {
		stop, hasStop = t.KtNextLeaf(t.LastLeaf(c.root))
	}
	leaves := ctx.lineLeaves(c.root)
	n := len(leaves)
	if hasStop {
		for i, l := range leaves {
			if l == stop {
				n = i
				break
			}
		}
	}
	return t.LineLength(leaves[:n]) > r.maxLen
}

func (r *chainMethodContinuation) fixBefore(ctx *FileContext, c *chainedExpression) {
	t := ctx.Tree
	wrap := r.wrapBefore(t, c)
	exceeds := r.exceedsMaxLineLength(ctx, c)
	visited := c.ops[0]
	for _, op := range c.ops {
		parent, ok := t.ParentOK(op)
		if !ok {
			continue
		}
		if t.Kind(parent) == DOT_QUALIFIED_EXPRESSION {
			if p, ok := t.PrevCodeSibling(op); ok && t.Kind(p) == CLASS_LITERAL_EXPRESSION {
				if n, ok := t.NextCodeSibling(op); ok && t.Kind(n) == REFERENCE_EXPRESSION && t.Str(t.FirstLeaf(n)) == "java" {
					continue
				}
			}
		}
		if isNestedReferenceExpression(t, parent) {
			continue
		}
		if r.sameLineAsClosingElement(t, op) {
			if ws, ok := t.KtPrevLeaf(op); ok && t.IsWhiteSpaceWithNewline(ws) {
				ctx.emitFix(visited, t.Start(op), "Unexpected newline before '"+t.Str(op)+"'", func() []Edit { return []Edit{removeEdit(t, ws)} })
			}
			continue
		}
		comment := false
		for ch := range children(t, parent) {
			comment = comment || t.IsPartOfComment(ch)
		}
		if wrap || exceeds || comment {
			p, ok := t.KtPrevLeaf(op)
			if ok && t.IsCode(p) {
				ok = false
			}
			if !ok || t.IsPartOfComment(p) || t.IsWhiteSpaceWithoutNewline(p) {
				ctx.emitFix(visited, t.Start(op), "Expected newline before '"+t.Str(op)+"'", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, op, r.ic.childIndentOf(t, parent))}
				})
			}
		}
	}
}

func (r *chainMethodContinuation) sameLineAsClosingElement(t *Tree, op NodeID) bool {
	closing, ok := t.KtPrevLeafMatching(op, func(l NodeID) bool { return !t.IsWhiteSpace(l) && t.TextLen(l) != 0 })
	if !ok {
		return false
	}
	switch t.Kind(closing) {
	case CLOSING_QUOTE, RBRACE, RBRACKET, RPAR:
	default:
		return false
	}
	if l, ok := t.KtPrevLeaf(closing); ok && t.IsWhiteSpaceWithNewline(l) {
		return true
	}
	if t.Kind(closing) == CLOSING_QUOTE {
		if p, ok := t.ParentOK(closing); ok && t.Kind(p) == STRING_TEMPLATE {
			for c := range children(t, p) {
				if t.Str(c) == "\n" {
					return true
				}
			}
		}
	}
	return false
}

func isNestedReferenceExpression(t *Tree, n NodeID) bool {
	rhsRef := func(x NodeID) bool {
		l, ok := t.LastChild(x)
		return ok && t.Kind(l) == REFERENCE_EXPRESSION
	}
	if t.Kind(n) != DOT_QUALIFIED_EXPRESSION {
		return false
	}
	f, ok := t.FirstChild(n)
	return ok && (t.Kind(f) == REFERENCE_EXPRESSION || rhsRef(f)) && rhsRef(n)
}
