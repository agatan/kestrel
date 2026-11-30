package lint

// ktlint rules: SpacingAroundColon, SpacingAroundParens, TypeParameterListSpacing (see ktlint_rules1.go for the license).

import (
	. "github.com/agatan/ktrs/go/internal/syntax"
)

func kindIs(t *Tree, n NodeID, ok bool, kind Kind) bool { return ok && t.Kind(n) == kind }

func init() {
	register("SpacingAroundColon", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) { spacingAroundColon(ctx, detekt1) }), nil
	})
	register("SpacingAroundParens", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) { spacingAroundParens(ctx, detekt1) }), nil
	})
	register("TypeParameterListSpacing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) { typeParameterListSpacing(ctx, ic) }), nil
	})
}

func colonSpacingBefore(t *Tree, n NodeID) bool {
	p, ok := t.ParentOK(n)
	if !ok {
		return false
	}
	switch t.Kind(p) {
	case CLASS, OBJECT_DECLARATION, SECONDARY_CONSTRUCTOR, TYPE_CONSTRAINT:
		return true
	}
	return parentKind(t, p) == TYPE_PARAMETER_LIST
}

func colonSpacingAfter(t *Tree, n NodeID) bool {
	k := parentKind(t, n)
	return k == ANNOTATION || k == ANNOTATION_ENTRY
}

func colonNewlineBeforeFix(t *Tree, n, prevLeaf NodeID) []Edit {
	text := t.StrRange(0, uint32(len(t.Text())))
	parent, hasParent := t.ParentOK(n)
	var firstNonCode NodeID
	hasFirst := false
	if hasParent {
		for c := range children(t, parent) {
			if c == n {
				break
			}
			if t.IsCode(c) {
				hasFirst = false
			} else if !hasFirst {
				firstNonCode, hasFirst = c, true
			}
		}
	}
	pk := Kind(0)
	if hasParent {
		pk = t.Kind(parent)
	}
	if hasParent && (pk == PROPERTY || pk == FUN) {
		if !hasFirst {
			return nil
		}
		movedStart := t.Start(firstNonCode)
		moved := text[movedStart:t.Start(n)]
		var edits []Edit
		removeMoved := false
		if eq, ok := t.NextSiblingMatching(n, func(s NodeID) bool { return t.Kind(s) == EQ }); ok {
			if ns, ok := t.NextSibling(eq); ok {
				removeMoved = true
				if t.IsWhiteSpace(ns) {
					edits = append(edits, replaceEdit(t, ns, moved))
				} else {
					edits = append(edits, insertAt(t.Start(ns), moved))
				}
			}
		}
		if block, ok := t.NextSiblingMatching(n, func(s NodeID) bool { return t.Kind(s) == BLOCK }); ok {
			removeMoved = true
			end := t.Start(n)
			if t.IsWhiteSpaceWithNewline(prevLeaf) && t.End(prevLeaf) == end {
				end = t.Start(prevLeaf)
			}
			lbrace := t.Start(block)
			if c, ok := t.FirstChild(block); ok {
				lbrace = t.End(c)
			}
			if movedStart < end {
				edits = append(edits, insertAt(lbrace, text[movedStart:end]))
			}
		}
		if removeMoved {
			edits = append(edits, Edit{Start: movedStart, End: t.Start(n)})
		}
		return edits
	}
	if l, ok := t.KtPrevLeaf(prevLeaf); ok && t.IsPartOfComment(l) {
		if !hasFirst {
			return nil
		}
		movedStart := t.Start(firstNonCode)
		moved := text[movedStart:t.Start(n)]
		before := ""
		if colonSpacingBefore(t, n) {
			before = " "
		}
		edits := []Edit{{Start: movedStart, End: t.Start(n), Replacement: before}}
		if nl, ok := t.KtNextLeaf(n); !ok {
			edits = append(edits, insertAt(t.End(n), moved))
		} else if t.IsWhiteSpace(nl) {
			edits = append(edits, replaceEdit(t, nl, moved))
		} else {
			edits = append(edits, insertAt(t.Start(nl), moved))
		}
		return edits
	}
	ws := t.Str(prevLeaf)
	first := removeEdit(t, prevLeaf)
	if colonSpacingBefore(t, n) {
		first = replaceEdit(t, prevLeaf, " ")
	}
	return []Edit{first, upsertWhitespaceAfter(t, n, ws)}
}

func spacingAroundColon(ctx *FileContext, detekt1 bool) {
	t := ctx.Tree
nodes:
	for _, n := range ctx.Nodes(COLON) {
		if detekt1 {
			for a := range ancestors(t, n) {
				if k := t.Kind(a); k == ANNOTATION || k == ANNOTATION_ENTRY {
					continue nodes
				}
			}
		}
		if p, ok := t.KtPrevLeaf(n); ok && t.IsWhiteSpaceWithNewline(p) {
			ctx.emitFix(n, t.Start(p), `Unexpected newline before ":"`, func() []Edit { return colonNewlineBeforeFix(t, n, p) })
		}
		before, after := colonSpacingBefore(t, n), colonSpacingAfter(t, n)
		prev, hasPrev := t.PrevSibling(n)
		next, hasNext := t.NextSibling(n)
		if hasPrev && t.IsWhiteSpaceWithoutNewline(prev) && !before {
			ctx.emitFix(n, t.Start(n), `Unexpected spacing before ":"`, func() []Edit { return []Edit{removeEdit(t, prev)} })
		}
		if hasNext && t.IsWhiteSpaceWithoutNewline(next) && after {
			ctx.emitFix(n, t.Start(n), `Unexpected spacing after ":"`, func() []Edit { return []Edit{removeEdit(t, next)} })
		}
		missingBefore := !(hasPrev && t.IsWhiteSpace(prev)) && before
		missingAfter := !(hasNext && t.IsWhiteSpace(next)) && !after
		switch {
		case missingBefore && missingAfter:
			ctx.emitFix(n, t.Start(n), `Missing spacing around ":"`, func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, n, " "), upsertWhitespaceAfter(t, n, " ")}
			})
		case missingBefore:
			ctx.emitFix(n, t.Start(n), `Missing spacing before ":"`, func() []Edit { return []Edit{upsertWhitespaceBefore(t, n, " ")} })
		case missingAfter:
			ctx.emitFix(n, t.Start(n)+1, `Missing spacing after ":"`, func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
		}
	}
}

func parenUnexpectedSpacingBefore(t *Tree, n, prev NodeID, hasPrev bool) bool {
	if !hasPrev || !t.IsWhiteSpace(prev) {
		return false
	}
	if t.TextContains(prev, '\n') {
		return parenHasNoNewlineAfterLpar(t, n)
	}
	parent, hasParent := t.ParentOK(n)
	gp, hasGp := NodeID(0), false
	if hasParent {
		gp, hasGp = t.ParentOK(parent)
	}
	switch t.Kind(n) {
	case LPAR:
		if !hasParent || (t.Kind(parent) != VALUE_PARAMETER_LIST && t.Kind(parent) != VALUE_ARGUMENT_LIST) {
			return false
		}
		bw, hasBw := t.KtPrevLeaf(prev)
		if kindIs(t, bw, hasBw, IDENTIFIER) && !kindIs(t, gp, hasGp, FUNCTION_TYPE) {
			return true
		}
		if kindIs(t, bw, hasBw, SUPER_KEYWORD) {
			return true
		}
		if hasBw {
			if p, ok := t.ParentOK(bw); ok && t.Kind(p) == PRIMARY_CONSTRUCTOR {
				return true
			}
		}
		ps, hasPs := t.PrevSibling(prev)
		return kindIs(t, gp, hasGp, SUPER_TYPE_CALL_ENTRY) && kindIs(t, ps, hasPs, CONSTRUCTOR_CALLEE)
	case RPAR:
		ps, hasPs := t.PrevSibling(prev)
		return !kindIs(t, ps, hasPs, LPAR)
	}
	return false
}

func parenHasNoNewlineAfterLpar(t *Tree, n NodeID) bool {
	parent, ok := t.ParentOK(n)
	if !ok {
		return false
	}
	var prev, prevPrev NodeID
	hasPrev, hasPrevPrev := false, false
	newlineSinceLpar := false
	for c := range children(t, parent) {
		if c == n {
			break
		}
		if hasPrev {
			if t.Kind(prev) == LPAR {
				newlineSinceLpar = false
			} else if t.TextContains(prev, '\n') {
				newlineSinceLpar = true
			}
		}
		prevPrev, hasPrevPrev = prev, hasPrev
		prev, hasPrev = c, true
	}
	if !hasPrev || !t.IsWhiteSpaceWithNewline(prev) || kindIs(t, prevPrev, hasPrevPrev, LPAR) {
		return false
	}
	return !newlineSinceLpar
}

func isCommentKind(k Kind) bool { return k == EOL_COMMENT || k == BLOCK_COMMENT || k == DOC_COMMENT }

func parenUnexpectedSpacingAfter(t *Tree, n, next NodeID, hasNext bool) bool {
	if t.Kind(n) != LPAR {
		return false
	}
	if ws, ok := t.NextSibling(n); ok && t.IsWhiteSpaceWithNewline(ws) {
		other := false
		for s, ok := t.NextSibling(ws); ok && t.Kind(s) != RPAR; s, ok = t.NextSibling(s) {
			if t.IsWhiteSpaceWithNewline(s) {
				other = true
				break
			}
		}
		if !other {
			return true
		}
	}
	if !hasNext {
		return false
	}
	after, hasAfter := t.KtNextLeaf(next)
	if hasAfter && isCommentKind(t.Kind(after)) {
		return false
	}
	return t.IsWhiteSpaceWithoutNewline(next) || (t.IsWhiteSpaceWithNewline(next) && kindIs(t, after, hasAfter, RPAR))
}

func parenKtlint050Spacing(t *Tree, n, prev NodeID, hasPrev bool, next NodeID, hasNext bool) (bool, bool) {
	before := false
	if hasPrev && t.IsWhiteSpaceWithoutNewline(prev) {
		bw, hasBw := t.KtPrevLeaf(prev)
		parent, hasParent := t.ParentOK(n)
		if t.Kind(n) == LPAR {
			gp, hasGp := NodeID(0), false
			if hasParent {
				gp, hasGp = t.ParentOK(parent)
			}
			ctor := false
			if hasBw {
				if p, ok := t.ParentOK(bw); ok && t.Kind(p) == PRIMARY_CONSTRUCTOR {
					ctor = true
				}
			}
			before = ((kindIs(t, bw, hasBw, IDENTIFIER) && !kindIs(t, gp, hasGp, FUNCTION_TYPE)) || kindIs(t, bw, hasBw, SUPER_KEYWORD) || ctor) &&
				hasParent && (t.Kind(parent) == VALUE_PARAMETER_LIST || t.Kind(parent) == VALUE_ARGUMENT_LIST)
		} else {
			before = !kindIs(t, bw, hasBw, LPAR)
		}
	}
	after := false
	if hasNext && t.IsWhiteSpace(next) {
		aw, hasAw := t.KtNextLeaf(next)
		if t.Kind(n) == LPAR {
			after = (!t.TextContains(next, '\n') || kindIs(t, aw, hasAw, RPAR)) && !(hasAw && isCommentKind(t.Kind(aw)))
		} else {
			after = t.IsWhiteSpaceWithoutNewline(next) && kindIs(t, aw, hasAw, RPAR)
		}
	}
	return before, after
}

func spacingAroundParens(ctx *FileContext, detekt1 bool) {
	t := ctx.Tree
	for _, k := range []Kind{LPAR, RPAR} {
		text := "("
		if k == RPAR {
			text = ")"
		}
		for _, n := range ctx.Nodes(k) {
			prev, hasPrev := t.KtPrevLeaf(n)
			next, hasNext := t.KtNextLeaf(n)
			var before, after bool
			if detekt1 {
				before, after = parenKtlint050Spacing(t, n, prev, hasPrev, next, hasNext)
			} else {
				before, after = parenUnexpectedSpacingBefore(t, n, prev, hasPrev), parenUnexpectedSpacingAfter(t, n, next, hasNext)
			}
			before, after = before && hasPrev, after && hasNext
			switch {
			case before && after:
				ctx.emitFix(n, t.Start(n), `Unexpected spacing around "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, prev), removeEdit(t, next)} })
			case before:
				ctx.emitFix(n, t.Start(prev), `Unexpected spacing before "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, prev)} })
			case after:
				ctx.emitFix(n, t.Start(n)+1, `Unexpected spacing after "`+text+`"`, func() []Edit { return []Edit{removeEdit(t, next)} })
			}
		}
	}
}

func typeParamVisitWhitespace(ctx *FileContext, visited, ws NodeID, expected string) {
	t := ctx.Tree
	if t.Str(ws) == expected {
		return
	}
	switch {
	case expected == "":
		ctx.emitFix(visited, t.Start(ws), "No whitespace expected", func() []Edit { return []Edit{removeEdit(t, ws)} })
	case t.IsWhiteSpaceWithoutNewline(ws) && expected[0] == '\n':
		ctx.emitFix(visited, t.Start(ws), "Expected a newline", func() []Edit { return []Edit{replaceEdit(t, ws, expected)} })
	case expected == " ":
		ctx.emitFix(visited, t.Start(ws), "Expected a single space", func() []Edit { return []Edit{replaceEdit(t, ws, expected)} })
	}
}

func typeParamSingleSpaceExpected(ctx *FileContext, visited, n NodeID) {
	t := ctx.Tree
	if t.Str(n) == " " {
		return
	}
	if t.IsWhiteSpaceWithNewline(n) {
		ctx.emitFix(visited, t.Start(n), "Expected a single space instead of newline", func() []Edit { return []Edit{replaceEdit(t, n, " ")} })
	} else {
		ctx.emitFix(visited, t.Start(n), "Expected a single space", func() []Edit { return []Edit{upsertWhitespaceBefore(t, n, " ")} })
	}
}

func typeParameterListSpacing(ctx *FileContext, ic *indentConfig) {
	t := ctx.Tree
	for _, n := range ctx.Nodes(TYPE_PARAMETER_LIST) {
		switch parentKind(t, n) {
		case CLASS:
			if ws, ok := t.PrevSibling(n); ok && t.IsWhiteSpace(ws) {
				typeParamVisitWhitespace(ctx, n, ws, "")
			}
			if ws, ok := t.NextSibling(n); ok && t.IsWhiteSpace(ws) {
				if c, ok := t.NextCodeSibling(ws); ok && t.Kind(c) == PRIMARY_CONSTRUCTOR {
					if _, ok := t.FindChild(c, CONSTRUCTOR_KEYWORD); ok {
						if !t.IsWhiteSpaceWithNewline(ws) && t.Str(ws) != " " {
							ctx.emitFix(n, t.Start(ws), "Expected a single space", func() []Edit { return []Edit{upsertWhitespaceBefore(t, ws, " ")} })
						}
					} else {
						typeParamVisitWhitespace(ctx, n, ws, "")
					}
				}
				if c, ok := t.NextCodeSibling(ws); ok && t.Kind(c) == CLASS_BODY {
					typeParamSingleSpaceExpected(ctx, n, ws)
				}
			}
		case TYPEALIAS:
			if ws, ok := t.PrevSibling(n); ok && t.IsWhiteSpace(ws) {
				typeParamVisitWhitespace(ctx, n, ws, "")
			}
			if ws, ok := t.NextSibling(n); ok && t.IsWhiteSpace(ws) {
				if c, ok := t.NextCodeSibling(ws); ok && t.Kind(c) == EQ {
					typeParamSingleSpaceExpected(ctx, n, ws)
				}
			}
		case FUN:
			if p, ok := t.KtPrevLeaf(n); ok {
				if t.IsWhiteSpace(p) {
					typeParamSingleSpaceExpected(ctx, n, p)
				} else if f, ok := t.FirstChild(n); ok {
					typeParamSingleSpaceExpected(ctx, n, f)
				}
			}
			if l, ok := t.LastChild(n); ok {
				if nl, ok := t.KtNextLeaf(l); ok {
					typeParamSingleSpaceExpected(ctx, n, nl)
				}
			}
		}
		expected := func() string {
			if t.TextContains(n, '\n') {
				return ic.childIndentOf(t, n)
			}
			return ""
		}
		if lt, ok := t.FindChild(n, LT); ok {
			if ws, ok := t.NextSibling(lt); ok && t.IsWhiteSpace(ws) {
				typeParamVisitWhitespace(ctx, n, ws, expected())
			}
		}
		if gt, ok := t.FindChild(n, GT); ok {
			if ws, ok := t.PrevSibling(gt); ok && t.IsWhiteSpace(ws) {
				typeParamVisitWhitespace(ctx, n, ws, expected())
			}
		}
	}
}
