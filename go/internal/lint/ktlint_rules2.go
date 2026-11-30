package lint

// ktlint rules, part 2 (see ktlint_rules1.go).

import (
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// firstLeafAfter / firstLeafBefore are leaves(forward).firstOrNull().
func firstLeafAfter(t *Tree, n NodeID) (NodeID, bool) {
	var r NodeID
	found := false
	t.LeavesAfter(n, func(l NodeID) bool { r, found = l, true; return false })
	return r, found
}

func firstLeafBefore(t *Tree, n NodeID) (NodeID, bool) {
	var r NodeID
	found := false
	t.LeavesBefore(n, func(l NodeID) bool { r, found = l, true; return false })
	return r, found
}

// spacingAround reports whitespace before/after node (both, before, after) with fixes.
func spacingAround(ctx *FileContext, node NodeID, p NodeID, hasP bool, n NodeID, hasN bool, around, before, after string, afterOffset uint32) {
	t := ctx.Tree
	switch {
	case hasP && hasN:
		ctx.emitFix(node, t.Start(node), around, func() []Edit { return []Edit{removeEdit(t, p), removeEdit(t, n)} })
	case hasP:
		ctx.emitFix(node, t.Start(p), before, func() []Edit { return []Edit{removeEdit(t, p)} })
	case hasN:
		ctx.emitFix(node, afterOffset, after, func() []Edit { return []Edit{removeEdit(t, n)} })
	}
}

func init() {
	ktSimple("SpacingAroundRangeOperator", func(ctx *FileContext) {
		t := ctx.Tree
		for _, k := range []struct {
			kind Kind
			op   string
		}{{RANGE, ".."}, {RANGE_UNTIL, "..<"}} {
			for _, n := range ctx.Nodes(k.kind) {
				p, hasP := prevLeafIf(t, n, t.IsWhiteSpace)
				x, hasX := nextLeafIf(t, n, t.IsWhiteSpace)
				spacingAround(ctx, n, p, hasP, x, hasX, `Unexpected spacing around "`+k.op+`"`, `Unexpected spacing before "`+k.op+`"`,
					`Unexpected spacing after "`+k.op+`"`, t.Start(x))
			}
		}
	})

	ktSimple("NoEmptyClassBody", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(CLASS_BODY) {
			lbrace, ok := t.FirstChild(n)
			if !ok || t.Kind(lbrace) != LBRACE {
				continue
			}
			l, ok := t.KtNextLeafMatching(lbrace, func(l NodeID) bool { return !t.IsWhiteSpace(l) })
			if !ok || t.Kind(l) != RBRACE || t.IsPartOf(n, OBJECT_LITERAL) {
				continue
			}
			// parent.firstChildNode.children() has no child with the text `companion`.
			companion := false
			if p, ok := t.ParentOK(n); ok {
				if first, ok := t.FirstChild(p); ok {
					for c := range children(t, first) {
						companion = companion || t.Str(c) == "companion"
					}
				}
			}
			if companion {
				continue
			}
			ctx.emitFix(n, t.Start(n), `Unnecessary block ("{}")`, func() []Edit {
				start := t.Start(n)
				if p, ok := t.PrevSibling(n); ok && t.IsWhiteSpace(p) {
					start = t.Start(p)
				}
				return []Edit{{Start: start, End: t.End(n)}}
			})
		}
	})

	ktSimple("CommentWrapping", func(ctx *FileContext) {
		t := ctx.Tree
		nlOrNone := func(n NodeID, ok bool) bool { return !ok || t.IsWhiteSpaceWithNewline(n) }
		for _, n := range ctx.Nodes(BLOCK_COMMENT) {
			before, after := n, n
			if l, ok := firstLeafBefore(t, n); ok && t.IsWhiteSpaceWithoutNewline(l) {
				before = l
			}
			if l, ok := firstLeafAfter(t, n); ok && t.IsWhiteSpaceWithoutNewline(l) {
				after = l
			}
			bp, hasBP := t.KtPrevLeaf(before)
			an, hasAN := t.KtNextLeaf(after)
			if !nlOrNone(bp, hasBP) && !nlOrNone(an, hasAN) {
				if t.HasNewlineInClosedRange(before, after) {
					ctx.emit(n, t.Start(n), "A block comment starting on same line as another element and ending on another line before another element is disallowed")
				} else if !(t.Kind(bp) == LBRACE && t.Kind(an) == RBRACE) {
					ctx.emit(n, t.Start(n), "A block comment in between other elements on the same line is disallowed")
				}
				continue
			}
			if !nlOrNone(bp, hasBP) && t.TextContains(n, '\n') {
				ctx.emit(n, t.Start(n), "A block comment after any other element on the same line must be separated by a new line")
			}
			if hasAN && !t.IsWhiteSpaceWithNewline(an) {
				ctx.emitFix(n, t.Start(an), "A block comment may not be followed by any other element on that same line", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, an, t.KtIndent(n))}
				})
			}
		}
	})

	ktSimple("FunctionTypeReferenceSpacing", func(ctx *FileContext) {
		t := ctx.Tree
		visit := func(fun, start NodeID) {
			for c, ok := start, true; ok && t.Kind(c) != VALUE_PARAMETER_LIST; c, ok = t.NextSibling(c) {
				if t.IsWhiteSpace(c) && t.TextLen(c) > 0 {
					ctx.emitFix(fun, t.Start(c), "Unexpected whitespace", func() []Edit { return []Edit{removeEdit(t, c)} })
				}
			}
		}
		for _, n := range ctx.Nodes(FUN) {
			// findFunctionReceiverTypeReference: a TYPE_REFERENCE child before the parameters.
			tr := none
			for c := range children(t, n) {
				if t.Kind(c) == VALUE_PARAMETER_LIST {
					break
				}
				if t.Kind(c) == TYPE_REFERENCE {
					tr = c
					break
				}
			}
			if tr == none {
				continue
			}
			if nt, ok := t.FirstChild(tr); ok && t.Kind(nt) == NULLABLE_TYPE {
				if first, ok := t.FirstChild(nt); ok {
					visit(n, first)
				}
			}
			visit(n, tr)
		}
	})

	ktSimple("SpacingAroundComma", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(COMMA) {
			if t.IsPartOfString(n) {
				continue
			}
			if prev, ok := prevLeafIf(t, n, t.IsWhiteSpace); ok {
				ctx.emitFix(n, t.Start(prev), `Unexpected spacing before ","`, func() []Edit {
					l, ok := t.KtPrevLeafMatching(prev, func(l NodeID) bool { return !t.IsWhiteSpace(l) })
					precededByComment := ok && t.IsPartOfComment(l)
					if ps, ok := t.KtPrevCodeLeaf(n); ok && precededByComment && t.IsWhiteSpaceWithNewline(prev) {
						// A comma on a new line after a comment moves before the comment (ktlint #367).
						edits := []Edit{insertAt(t.End(ps), ","), removeEdit(t, n)}
						if x, ok := nextLeafIf(t, n, t.IsWhiteSpace); ok {
							edits = append(edits, removeEdit(t, x))
						}
						return edits
					}
					return []Edit{removeEdit(t, prev)}
				})
			}
			if x, ok := t.KtNextLeaf(n); ok && !t.IsWhiteSpace(x) && t.Kind(x) != RPAR && t.Kind(x) != RBRACKET && t.Kind(x) != GT {
				ctx.emitFix(n, t.Start(n)+1, `Missing spacing after ","`, func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
			}
		}
	})

	ktSimple("SpacingAroundSquareBrackets", func(ctx *FileContext) {
		t := ctx.Tree
		for _, k := range []struct {
			kind Kind
			text string
		}{{LBRACKET, "["}, {RBRACKET, "]"}} {
			for _, n := range ctx.Nodes(k.kind) {
				p, hasP := prevLeafIf(t, n, t.IsWhiteSpaceWithoutNewline)
				x, hasX := nextLeafIf(t, n, t.IsWhiteSpaceWithoutNewline)
				before := hasP
				if par, ok := t.ParentOK(n); ok && t.Kind(par) == COLLECTION_LITERAL_EXPRESSION {
					// Allow `fooBaz = [\n "foo"\n]`, disallow `["foo", "bar" ]`.
					before = k.kind == RBRACKET && hasP
				}
				after := k.kind == LBRACKET && hasX
				spacingAround(ctx, n, p, before, x, after, "Unexpected spacing around '"+k.text+"'", "Unexpected spacing before '"+k.text+"'",
					"Unexpected spacing after '"+k.text+"'", t.Start(n)+1)
			}
		}
	})

	ktSimple("UnnecessaryParenthesesBeforeTrailingLambda", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(VALUE_ARGUMENT_LIST) {
			empty := true
			for c := range children(t, n) {
				if t.Kind(c) != LPAR && t.Kind(c) != RPAR {
					empty = false
				}
			}
			if !empty || !t.IsPartOf(n, CALL_EXPRESSION) {
				continue
			}
			prev, hasPrev := t.PrevCodeSibling(n)
			// isNotPrecededByCallExpressionEndingWithLambdaArgument
			if hasPrev && t.Kind(prev) == CALL_EXPRESSION {
				continue
			}
			if x, ok := t.NextCodeSibling(n); !ok || t.Kind(x) != LAMBDA_ARGUMENT {
				continue
			}
			ctx.emitFix(n, t.Start(n), "Empty parentheses in function call followed by lambda are unnecessary", func() []Edit {
				return []Edit{removeEdit(t, n)}
			})
		}
	})

	ktSimple("BlockCommentInitialStarAlignment", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(BLOCK_COMMENT) {
			text := t.Str(n)
			if !strings.Contains(text, "\n") {
				continue
			}
			expected := t.KtIndentWithoutNewline(n) + " *"
			offset := t.Start(n)
			var modified []string
			changed := false
			for _, line := range strings.Split(text, "\n") {
				// CONTINUATION_COMMENT_REGEX = ^([\t ]+\*)(.*)$
				ws := len(line) - len(strings.TrimLeft(line, " \t"))
				if ws > 0 && strings.HasPrefix(line[ws:], "*") && line[:ws+1] != expected {
					changed = true
					ctx.emitFix(n, offset+uint32(ws+1), "Initial star should align with start of block comment", func() []Edit { return nil })
					modified = append(modified, expected+line[ws+1:])
				} else {
					modified = append(modified, line)
				}
				offset += uint32(len(line)) + 1
			}
			if changed && ctx.Autocorrect {
				// All findings of the comment share one edit, attached to the last finding.
				ctx.findings[len(ctx.findings)-1].Edits = []Edit{replaceEdit(t, n, strings.Join(modified, "\n"))}
			}
		}
	})

	ktSimple("NoConsecutiveBlankLines", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(WHITE_SPACE) {
			if p, ok := t.ParentOK(n); ok {
				if f, ok := t.FirstChild(p); ok && f == n {
					continue
				}
			}
			text := t.Str(n)
			newlines := strings.Count(text, "\n")
			if newlines < 2 {
				continue
			}
			_, hasNext := t.KtNextLeaf(n)
			eof := !hasNext
			between := false
			if p, ok := t.KtPrevCodeLeaf(n); ok && t.Kind(p) == IDENTIFIER {
				if pp, ok := t.ParentOK(p); ok && t.Kind(pp) == CLASS {
					if x, ok := t.NextSibling(n); ok && t.Kind(x) == PRIMARY_CONSTRUCTOR {
						between = true
					}
				}
			}
			if newlines > 2 || eof || between {
				split := strings.SplitN(text, "\n", 3)
				first, second := split[0], split[1]
				offset := t.Start(n) + uint32(len(first)+len(second))
				if between {
					offset++
				} else {
					offset += 2
				}
				ctx.emitFix(n, offset, "Needless blank line(s)", func() []Edit {
					s := first + "\n"
					if !eof && !between {
						s += "\n"
					}
					return []Edit{replaceEdit(t, n, s+text[strings.LastIndexByte(text, '\n')+1:])}
				})
			}
		}
	})

	ktSimple("NoUnitReturn", func(ctx *FileContext) {
		t := ctx.Tree
		for _, n := range ctx.Nodes(TYPE_REFERENCE) {
			fun, ok := t.ParentOK(n)
			if !ok || t.Kind(fun) != FUN || t.Str(n) != "Unit" {
				continue
			}
			s, ok := t.NextCodeSibling(n)
			if !ok {
				continue
			}
			if c, ok := t.FirstChild(s); !ok || t.Kind(c) != LBRACE {
				continue
			}
			ctx.emitFix(n, t.Start(n), `Unnecessary "Unit" return type`, func() []Edit {
				var edits []Edit
				if colon, ok := t.FindChild(fun, COLON); ok {
					edits = append(edits, removeEdit(t, colon))
				}
				colonRemoved := len(edits) > 0
				start := t.Start(n)
				if p, ok := t.KtPrevLeaf(n); ok && t.IsWhiteSpace(p) {
					pp, ok := t.KtPrevLeaf(p)
					if colonRemoved || !ok || t.Kind(pp) != COLON {
						start = t.Start(p)
					}
				}
				return append(edits, Edit{Start: start, End: t.End(n)})
			})
		}
	})
}
