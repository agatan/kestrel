package lint

// ktlint rules, part 4 (see ktlint_rules1.go): the block wrapping of MultiLineIfElse,
// IfElseBracing and MultilineLoop, and other small rules.

import (
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// missingBraces is beforeVisitChildNodes of MultiLineIfElse for a THEN/ELSE node: its first
// child (the reported element) when braces are missing.
func missingBraces(t *Tree, n NodeID) (NodeID, bool) {
	first, hasFirst := t.FirstChild(n)
	if hasFirst && t.Kind(first) == BLOCK {
		return 0, false
	}
	if t.Kind(n) == ELSE && hasFirst && (t.Kind(first) == BINARY_EXPRESSION || t.Kind(first) == DOT_QUALIFIED_EXPRESSION) {
		// Allow `} else { .. } ?: "something-else"` and `} else { .. }.plus("foo")`.
		if c, ok := t.FirstChild(first); ok && t.Kind(c) == IF {
			return 0, false
		}
	}
	prev, ok := t.PrevSibling(n)
	if !ok {
		return 0, false
	}
	if !t.TextContains(prev, '\n') {
		if !hasFirst || t.Kind(first) == IF {
			return 0, false
		}
		if p, ok := t.ParentOK(n); ok && !t.TextContains(p, '\n') {
			// Simple single line if statements, except a nested if-else-if on a single line.
			if g, ok := t.ParentOK(p); !ok || t.Kind(g) != ELSE {
				return 0, false
			}
		}
	}
	return first, hasFirst
}

// precedingWrappedThenIndent: for an ELSE whose sibling THEN is wrapped earlier in the same
// traversal, the indent of the `}` inserted for that THEN.
func precedingWrappedThenIndent(t *Tree, n NodeID, isWrapped func(NodeID) bool) (string, bool) {
	if t.Kind(n) != ELSE {
		return "", false
	}
	p, ok := t.ParentOK(n)
	if !ok {
		return "", false
	}
	then, ok := t.FindChild(p, THEN)
	if !ok || !isWrapped(then) {
		return "", false
	}
	firstPrev := then
	t.LeavesBefore(then, func(l NodeID) bool {
		if t.Kind(l) == RPAR {
			return false
		}
		firstPrev = l
		return true
	})
	return t.KtIndentWithoutNewline(firstPrev), true
}

// wrapInBlock is the text-edit translation of the autocorrect shared by MultiLineIfElse,
// IfElseBracing and MultilineLoop: wraps the content of node (a THEN, ELSE or loop BODY) in a
// block, moving the comments around it inside (see multi_line_if_else.rs).
func wrapInBlock(t *Tree, n NodeID, stop [2]Kind, ic *indentConfig, upsertNext bool, fallback string, hasFallback bool) []Edit {
	text := t.Str(RootNode)
	var prev []NodeID
	t.LeavesBefore(n, func(l NodeID) bool {
		if t.Kind(l) == stop[0] || t.Kind(l) == stop[1] {
			return false
		}
		prev = append(prev, l)
		return true
	})
	for i, j := 0, len(prev)-1; i < j; i, j = i+1, j-1 {
		prev[i], prev[j] = prev[j], prev[i]
	}
	var next []NodeID
	t.LeavesAfter(n, func(l NodeID) bool {
		if !t.IsWhiteSpaceWithoutNewline(l) && !t.IsPartOfComment(l) {
			return false
		}
		next = append(next, l)
		return true
	})
	for len(next) > 0 && t.IsWhiteSpaceWithoutNewline(next[len(next)-1]) {
		next = next[:len(next)-1]
	}
	firstIsWS := len(prev) > 0 && t.IsWhiteSpace(prev[0])
	leadingWS := 0
	for leadingWS < len(prev) && t.IsWhiteSpace(prev[leadingWS]) {
		leadingWS++
	}
	start, end := t.Start(n), t.End(n)
	if len(prev) > 0 {
		start = t.Start(prev[0])
	}
	if len(next) > 0 {
		end = t.End(next[len(next)-1])
	}
	anchor := n
	if len(prev) > 0 {
		anchor = prev[0]
	}
	var b strings.Builder
	for i := 0; i < leadingWS; i++ {
		if i == 0 {
			b.WriteByte(' ')
		} else {
			b.WriteString(t.Str(prev[i]))
		}
	}
	b.WriteByte('{')
	_, hasContent := t.FirstChild(n)
	if hasContent {
		skip := 0
		if firstIsWS {
			skip = 1
		}
		indent, found := "", false
		for i := len(prev) - 1; i >= skip && !found; i-- {
			if l := prev[i]; t.IsWhiteSpace(l) {
				if k := strings.LastIndexByte(t.Str(l), '\n'); k >= 0 {
					indent, found = t.Str(l)[k+1:], true
				}
			}
		}
		if !found {
			if hasFallback {
				indent = fallback
			} else {
				indent = t.KtIndentWithoutNewline(anchor)
			}
		}
		b.WriteString("\n" + indent + ic.indent)
	}
	if leadingWS < len(prev) {
		b.WriteString(text[t.Start(prev[leadingWS]):t.Start(n)])
	}
	b.WriteString(t.Str(n))
	b.WriteString(text[t.End(n):end])
	if hasContent {
		b.WriteByte('\n')
		if hasFallback {
			b.WriteString(fallback)
		} else {
			b.WriteString(t.KtIndentWithoutNewline(anchor))
		}
	}
	b.WriteByte('}')
	edits := []Edit{{Start: start, End: end, Replacement: b.String()}}
	if upsertNext {
		// node.nextSibling { !it.isPartOfComment20 }?.upsertWhitespaceBeforeMe(" ") after the next
		// leaves moved into the block.
		if x, ok := t.NextSiblingMatching(n, func(c NodeID) bool { return !t.IsPartOfComment(c) && t.Start(c) >= end }); ok {
			if t.IsWhiteSpace(x) {
				edits = append(edits, replaceEdit(t, x, " "))
			} else {
				edits = append(edits, insertAt(t.Start(x), " "))
			}
		}
	}
	return edits
}

// ifHasBracing is ASTNode?.hasBracing() of IfElseBracing.
func ifHasBracing(t *Tree, n NodeID, ok bool) bool {
	if !ok {
		return false
	}
	switch t.Kind(n) {
	case BLOCK:
		return true
	case IF:
		th, ok1 := t.FindChild(n, THEN)
		el, ok2 := t.FindChild(n, ELSE)
		return ifHasBracing(t, th, ok1) || ifHasBracing(t, el, ok2)
	}
	c, ok := t.FirstChild(n)
	return ifHasBracing(t, c, ok)
}

// whenSiblingsAfterArrow calls f on the siblings after the ARROW of entry until f returns true.
func whenSiblingsAfterArrow(t *Tree, entry NodeID, f func(NodeID) bool) bool {
	arrow, ok := t.FindChild(entry, ARROW)
	if !ok {
		return false
	}
	for s, ok := t.NextSibling(arrow); ok; s, ok = t.NextSibling(s) {
		if f(s) {
			return true
		}
	}
	return false
}

func isWrappableOperandBinary(t *Tree, n NodeID) bool {
	if t.Kind(n) != BINARY_EXPRESSION {
		return false
	}
	o, ok := t.FindChild(n, OPERATION_REFERENCE)
	if !ok {
		return false
	}
	f, ok := t.FirstChild(o)
	if !ok {
		return false
	}
	switch t.Kind(f) {
	case ANDAND, OROR, PLUS, MINUS, MUL, DIV:
		return true
	}
	return false
}

func init() {
	register("MultiLineIfElse", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, kind := range []Kind{THEN, ELSE} {
				for _, n := range ctx.Nodes(kind) {
					first, ok := missingBraces(t, n)
					if !ok {
						continue
					}
					ctx.emitFix(n, t.Start(first), "Missing { ... }", func() []Edit {
						fb, hasFB := precedingWrappedThenIndent(t, n, func(th NodeID) bool { _, ok := missingBraces(t, th); return ok })
						return wrapInBlock(t, n, [2]Kind{RPAR, ELSE_KEYWORD}, ic, kind == THEN, fb, hasFB)
					})
				}
			}
		}), nil
	})

	register("MultilineLoop", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(BODY) {
				first, ok := t.FirstChild(n)
				if !ok || t.Kind(first) == BLOCK {
					continue
				}
				// Single line loops are allowed when simple.
				if p, ok := t.ParentOK(n); !ok || !t.TextContains(p, '\n') {
					continue
				}
				ctx.emitFix(n, t.Start(first), "Missing { ... }", func() []Edit {
					return wrapInBlock(t, n, [2]Kind{RPAR, DO_KEYWORD}, ic, true, "", false)
				})
			}
		}), nil
	})

	register("IfElseBracing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		const msg = "All branches of the if statement should be wrapped between braces if at least one branch is wrapped between braces"
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			visit := func(ifNode, n NodeID) {
				offset := t.Start(n)
				if c, ok := t.FirstChild(n); ok {
					offset = t.Start(c)
				}
				ctx.emitFix(ifNode, offset, msg, func() []Edit {
					fb, hasFB := precedingWrappedThenIndent(t, n, func(th NodeID) bool { return !ifHasBracing(t, th, true) })
					return wrapInBlock(t, n, [2]Kind{RPAR, ELSE_KEYWORD}, ic, t.Kind(n) == THEN, fb, hasFB)
				})
			}
			for _, n := range ctx.Nodes(IF) {
				then, ok1 := t.FindChild(n, THEN)
				els, ok2 := t.FindChild(n, ELSE)
				if !ok1 || !ok2 {
					continue
				}
				parentBracing := false
				if p, ok := t.ParentOK(n); ok && t.Kind(p) == ELSE {
					pp, ok := t.ParentOK(p)
					parentBracing = ifHasBracing(t, pp, ok)
				}
				thenBracing, elseBracing := ifHasBracing(t, then, true), ifHasBracing(t, els, true)
				if parentBracing || thenBracing || elseBracing {
					if !thenBracing {
						visit(n, then)
					}
					if c, ok := t.FirstChild(els); !elseBracing && !(ok && t.Kind(c) == IF) {
						visit(n, els)
					}
				}
			}
		}), nil
	})

	register("ExpressionOperandWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			multilineOperand := func(n NodeID) bool {
				found := false
				t.LeavesInClosedRange(t.FirstLeaf(n), t.LastLeaf(n), func(l NodeID) bool {
					found = t.IsWhiteSpaceWithNewline(l)
					return !found
				})
				return found
			}
			isMultiline := func(n NodeID) bool {
				lhs, rhs := none, none
				for c := range children(t, n) {
					if t.IsCode(c) {
						if lhs == none {
							lhs = c
						}
						rhs = c
					}
				}
				if (lhs != none && multilineOperand(lhs)) || (rhs != none && multilineOperand(rhs)) {
					return true
				}
				for p := range ancestors(t, n) {
					if !isWrappableOperandBinary(t, p) {
						break
					}
					for c := range children(t, p) {
						if t.IsWhiteSpaceWithNewline(c) {
							return true
						}
					}
				}
				return false
			}
			for _, n := range ctx.Nodes(BINARY_EXPRESSION) {
				if !isWrappableOperandBinary(t, n) || !isMultiline(n) {
					continue
				}
				op, ok := t.FindChild(n, OPERATION_REFERENCE)
				if !ok {
					continue
				}
				x, hasX := t.NextSibling(op)
				if hasX && t.IsWhiteSpaceWithNewline(x) {
					continue
				}
				if hasX && t.IsWhiteSpaceWithoutNewline(x) {
					if y, ok := t.NextSibling(x); ok && t.Kind(y) == EOL_COMMENT {
						continue
					}
				}
				offset := t.End(op)
				if hasX && t.IsWhiteSpace(x) {
					offset += t.TextLen(x)
				}
				ctx.emitFix(n, offset, "Newline expected before operand in multiline expression", func() []Edit {
					return []Edit{upsertWhitespaceAfter(t, op, ic.siblingIndentOf(t, n))}
				})
			}
		}), nil
	})

	ktSimple("FunctionStartOfBodySpacing", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(FUN) {
			if eq, ok := t.FindChild(n, EQ); ok {
				ws, hasWS := prevLeafIf(t, eq, func(l NodeID) bool { return t.Kind(l) == WHITE_SPACE })
				switch {
				case !hasWS:
					ctx.emitFix(n, t.Start(eq), "Expected a single white space before assignment of expression body", func() []Edit {
						return []Edit{upsertWhitespaceBefore(t, eq, " ")}
					})
				case t.Str(ws) != " ":
					ctx.emitFix(n, t.Start(ws), "Unexpected whitespace", func() []Edit { return []Edit{upsertWhitespaceBefore(t, eq, " ")} })
				}
				wa, ok := nextLeafIf(t, eq, func(l NodeID) bool { return t.Kind(l) == WHITE_SPACE })
				if !(ok && (t.Str(wa) == " " || t.IsWhiteSpaceWithNewline(wa))) {
					ctx.emitFix(n, t.Start(eq), "Expected a single white space between assignment and expression body on same line", func() []Edit {
						return []Edit{upsertWhitespaceAfter(t, eq, " ")}
					})
				}
			}
			if block, ok := t.FindChild(n, BLOCK); ok {
				ws, ok := prevLeafIf(t, block, func(l NodeID) bool { return t.Kind(l) == WHITE_SPACE })
				if !ok || t.Str(ws) != " " {
					ctx.emitFix(n, t.Start(block), "Expected a single white space before start of function body", func() []Edit {
						if prev, ok := t.KtPrevLeaf(block); ok {
							return []Edit{upsertWhitespaceAfter(t, prev, " ")}
						}
						return nil
					})
				}
			}
		}
	})

	ktSimple("FunctionExpressionBody", func(ctx *FileContext) {
		t := ctx.Tree
		const msg = "Function body should be replaced with body expression"
		for _, block := range ctx.Nodes(BLOCK) {
			fun, ok := t.ParentOK(block)
			if !ok || t.Kind(fun) != FUN {
				continue
			}
			// containingOnly: the single child that is not a brace or whitespace.
			only, count := none, 0
			for c := range children(t, block) {
				if k := t.Kind(c); k != LBRACE && k != RBRACE && k != WHITE_SPACE {
					only = c
					count++
				}
			}
			if count != 1 {
				continue
			}
			if t.Kind(only) == RETURN {
				returns := 0
				for d, end := block+1, t.SubtreeEnd(block); d < end; d++ {
					if t.Kind(d) == RETURN_KEYWORD {
						returns++
					}
				}
				if returns <= 1 {
					if kw, ok := t.FindChild(only, RETURN_KEYWORD); ok {
						if cs, ok := t.NextSiblingMatching(kw, func(s NodeID) bool { return !t.IsWhiteSpace(s) }); ok {
							ctx.emitFix(block, t.Start(block), msg, func() []Edit {
								return []Edit{{Start: t.Start(block), End: t.End(block), Replacement: "= " + t.Str(cs)}}
							})
						}
					}
				}
			}
			if t.Kind(only) == THROW {
				ctx.emitFix(block, t.Start(block), msg, func() []Edit {
					start := t.Start(block)
					prev := none
					for c := range children(t, fun) {
						if c == block {
							break
						}
						prev = c
					}
					if prev != none && t.IsWhiteSpace(prev) {
						start = t.Start(prev)
					}
					unit := ": Unit"
					if _, ok := t.FindChild(fun, TYPE_REFERENCE); ok {
						unit = ""
					}
					return []Edit{{Start: start, End: t.End(block), Replacement: unit + " = " + t.Str(only)}}
				})
			}
		}
	})

	ktSimple("NoBlankLineInList", func(ctx *FileContext) {
		t := ctx.Tree
		isList := func(k Kind) bool {
			switch k {
			case SUPER_TYPE_LIST, TYPE_ARGUMENT_LIST, TYPE_CONSTRAINT_LIST, TYPE_PARAMETER_LIST, VALUE_ARGUMENT_LIST, VALUE_PARAMETER_LIST:
				return true
			}
			return false
		}
		visit := func(n NodeID, partOf Kind, single bool) {
			lines := strings.Split(t.Str(n), "\n")
			if len(lines) <= 2 {
				return
			}
			desc := strings.ReplaceAll(strings.ToLower(partOf.DebugName()), "_", " ")
			first, last := lines[0], lines[len(lines)-1]
			ctx.emitFix(n, t.Start(n)+1, "Unexpected blank line(s) in "+desc, func() []Edit {
				if single {
					return []Edit{replaceEdit(t, n, " ")}
				}
				return []Edit{replaceEdit(t, n, first+"\n"+last)}
			})
		}
		for _, n := range ctx.Nodes(WHITE_SPACE) {
			if strings.Count(t.Str(n), "\n") < 2 {
				continue
			}
			if p, ok := t.ParentOK(n); ok && isList(t.Kind(p)) {
				visit(n, t.Kind(p), false)
			}
			x, hasX := t.NextSibling(n)
			if hasX && isList(t.Kind(x)) {
				visit(n, t.Kind(x), t.Kind(x) == TYPE_CONSTRAINT_LIST)
			}
			if p, ok := t.PrevSibling(n); ok && isList(t.Kind(p)) {
				visit(n, t.Kind(p), hasX && t.Kind(x) == CLASS_BODY)
			}
		}
	})

	register("WhenEntryBracing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			hasBlock := func(e NodeID) bool {
				return whenSiblingsAfterArrow(t, e, func(s NodeID) bool { return t.Kind(s) == BLOCK })
			}
			multiline := func(e NodeID) bool { return whenSiblingsAfterArrow(t, e, t.IsWhiteSpaceWithNewline) }
			for _, n := range ctx.Nodes(WHEN) {
				entries := childrenOfKind(t, n, WHEN_ENTRY)
				anyBlock, anyMulti := false, false
				for _, e := range entries {
					anyBlock = anyBlock || hasBlock(e)
					anyMulti = anyMulti || multiline(e)
				}
				if !anyBlock && !anyMulti {
					continue
				}
				for _, e := range entries {
					if hasBlock(e) {
						continue
					}
					arrow, ok := t.FindChild(e, ARROW)
					if !ok {
						continue
					}
					nonWS, ok := t.NextSiblingMatching(arrow, func(s NodeID) bool { return !t.IsWhiteSpace(s) })
					if !ok {
						nonWS = arrow
					}
					ctx.emitFix(n, t.Start(nonWS), "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body", func() []Edit {
						indent := t.KtIndentWithoutNewline(e)
						bodyStart := t.End(e)
						if s, ok := t.NextSiblingMatching(arrow, func(s NodeID) bool { return !t.IsWhiteSpace(s) }); ok {
							bodyStart = t.Start(s)
						}
						s := " {" + ic.childIndentOf(t, arrow) + string(t.Text()[bodyStart:t.End(e)]) + "\n" + indent + "}"
						return []Edit{{Start: t.End(arrow), End: t.End(e), Replacement: s}}
					})
				}
			}
		}), nil
	})
}
