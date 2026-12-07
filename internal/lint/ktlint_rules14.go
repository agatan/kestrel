package lint

// ktlint rules: FunctionLiteral, ParameterListWrapping (see ktlint_rules1.go for the license).

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("FunctionLiteral", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &functionLiteralRule{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg)}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(FUNCTION_LITERAL) {
				if l, ok := t.FindChild(n, VALUE_PARAMETER_LIST); ok {
					r.visitParameterList(ctx, l)
				}
				if a, ok := t.FindChild(n, ARROW); ok {
					functionLiteralArrow(ctx, n, a)
				}
				if b, ok := t.FindChild(n, BLOCK); ok {
					r.visitBlock(ctx, n, b)
				}
			}
		}), nil
	})
	register("ParameterListWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &parameterListWrapping{style: ktCodeStyle(cfg), ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg)}
		return ruleFunc(func(ctx *FileContext) {
			for _, n := range ctx.Nodes(NULLABLE_TYPE) {
				r.visitNullableType(ctx, n)
			}
			for _, n := range ctx.Nodes(VALUE_PARAMETER_LIST) {
				r.visitList(ctx, n)
			}
		}), nil
	})
}

type functionLiteralRule struct {
	ic     *indentConfig
	maxLen int
}

// lineLengthUntilPrev is the line length of the leaves on n's line before the first leaf whose
// previous leaf is stop (all leaves when there is none).
func lineLengthUntilPrev(ctx *FileContext, n, stop NodeID, hasStop bool) int {
	t := ctx.Tree
	leaves := ctx.lineLeaves(n)
	for i, l := range leaves {
		p, ok := t.KtPrevLeaf(l)
		if ok == hasStop && (!ok || p == stop) {
			return t.LineLength(leaves[:i])
		}
	}
	return t.LineLength(leaves)
}

func (r *functionLiteralRule) visitParameterList(ctx *FileContext, list NodeID) {
	t := ctx.Tree
	count := len(childrenOfKind(t, list, VALUE_PARAMETER))
	if count > 1 || r.wrapFirstParameterToNewline(ctx, list) {
		if t.TextContains(list, '\n') || r.doesNotFitOnSameLineAsStart(ctx, list) {
			r.rewriteToMultiline(ctx, list)
		} else {
			functionLiteralSingleLine(ctx, list)
		}
	} else if !t.TextContains(list, '\n') {
		functionLiteralSingleLine(ctx, list)
	}
}

func (r *functionLiteralRule) doesNotFitOnSameLineAsStart(ctx *FileContext, list NodeID) bool {
	t := ctx.Tree
	p, ok := t.ParentOK(list)
	if !ok {
		return false
	}
	lbrace, ok := t.FindChild(p, LBRACE)
	if !ok {
		return false
	}
	single := 0
	t.LeavesInClosedRange(list, list, func(l NodeID) bool {
		if t.IsWhiteSpace(l) {
			single++
		} else {
			single += UTF16Len(t.Str(l))
		}
		return true
	})
	return lineLengthUntilPrev(ctx, lbrace, lbrace, true)+1+single+3 > r.maxLen
}

func (r *functionLiteralRule) wrapFirstParameterToNewline(ctx *FileContext, list NodeID) bool {
	t := ctx.Tree
	first, ok := t.FindChild(list, VALUE_PARAMETER)
	if !ok {
		return false
	}
	f, ok := t.ParentOK(list)
	if !ok || t.Kind(f) != FUNCTION_LITERAL {
		return false
	}
	l, ok := t.ParentOK(f)
	if !ok || t.Kind(l) != LAMBDA_EXPRESSION || parentKind(t, l) != LAMBDA_ARGUMENT {
		return false
	}
	stop, hasStop := t.KtNextLeafMatching(t.LastLeaf(first), func(l NodeID) bool {
		return !t.IsWhiteSpaceWithoutNewline(l) && !t.IsPartOfComment(l)
	})
	leaves := ctx.lineLeaves(list)
	n := len(leaves)
	if hasStop {
		for i, l := range leaves {
			if p, ok := t.KtPrevLeaf(l); ok && p == stop {
				n = i
				break
			}
		}
	}
	return t.LineLength(leaves[:n]) > r.maxLen
}

func (r *functionLiteralRule) rewriteToMultiline(ctx *FileContext, list NodeID) {
	t := ctx.Tree
	fl, ok := t.ParentOK(list)
	if !ok {
		return
	}
	for _, p := range childrenOfKind(t, list, VALUE_PARAMETER) {
		if l, ok := t.KtPrevLeaf(p); ok && t.IsWhiteSpaceWithoutNewline(l) {
			ctx.emitFix(fl, t.Start(p), "Newline expected before parameter", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, p, r.ic.childIndentOf(t, fl))}
			})
		}
	}
	if arrow, ok := t.FindChild(fl, ARROW); ok {
		if l, ok := t.KtPrevLeaf(arrow); ok && t.IsWhiteSpaceWithoutNewline(l) {
			ctx.emitFix(fl, t.Start(arrow), "Newline expected before arrow", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, arrow, r.ic.childIndentOf(t, fl))}
			})
		}
		r.wrapAfterArrow(ctx, fl, arrow)
	}
	if rb, ok := t.FindChild(fl, RBRACE); ok {
		r.wrapBeforeRbrace(ctx, fl, rb)
	}
}

func (r *functionLiteralRule) wrapAfterArrow(ctx *FileContext, visited, arrow NodeID) {
	t := ctx.Tree
	if l, ok := t.KtNextLeaf(arrow); ok && t.IsWhiteSpaceWithoutNewline(l) {
		ctx.emitFix(visited, t.End(arrow)-1, "Newline expected after arrow", func() []Edit {
			return []Edit{upsertWhitespaceAfter(t, arrow, r.ic.siblingIndentOf(t, arrow))}
		})
	}
}

func (r *functionLiteralRule) wrapBeforeRbrace(ctx *FileContext, visited, rb NodeID) {
	t := ctx.Tree
	if l, ok := t.KtPrevLeaf(rb); ok && t.IsWhiteSpaceWithoutNewline(l) {
		ctx.emitFix(visited, t.Start(rb), "Newline expected before closing brace", func() []Edit {
			return []Edit{upsertWhitespaceBefore(t, rb, r.ic.parentIndentOf(t, rb))}
		})
	}
}

func (r *functionLiteralRule) visitBlock(ctx *FileContext, visited, block NodeID) {
	t := ctx.Tree
	if !t.TextContains(block, '\n') && r.maxLen >= lineLengthUntilPrev(ctx, block, 0, false) {
		return
	}
	if prev, ok := t.PrevCodeSibling(block); ok {
		switch t.Kind(prev) {
		case ARROW:
			r.wrapAfterArrow(ctx, visited, prev)
		case LBRACE:
			if l, ok := t.KtNextLeaf(prev); !ok || !t.IsWhiteSpace(l) || t.IsWhiteSpaceWithoutNewline(l) {
				ctx.emitFix(visited, t.Start(prev), "Newline expected after opening brace", func() []Edit {
					return []Edit{upsertWhitespaceAfter(t, prev, r.ic.childIndentOf(t, prev))}
				})
			}
		}
	}
	if rb, ok := t.NextCodeSibling(block); ok && t.Kind(rb) == RBRACE {
		r.wrapBeforeRbrace(ctx, visited, rb)
	}
}

func functionLiteralSingleLine(ctx *FileContext, list NodeID) {
	t := ctx.Tree
	fl, ok := t.ParentOK(list)
	if !ok {
		return
	}
	if _, comment := t.PrevSiblingMatching(list, t.IsPartOfComment); !comment {
		if ws, ok := t.PrevSiblingMatching(list, t.IsWhiteSpaceWithNewline); ok {
			ctx.emitFix(fl, t.Start(list), "No newline expected before parameter", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, ws, " ")}
			})
		}
	}
	if ws, ok := t.NextSiblingMatching(list, t.IsWhiteSpace); ok && t.IsWhiteSpaceWithNewline(ws) {
		ctx.emitFix(fl, t.End(list), "No newline expected after parameter", func() []Edit {
			return []Edit{upsertWhitespaceAfter(t, ws, " ")}
		})
	}
}

func functionLiteralArrow(ctx *FileContext, fl, arrow NodeID) {
	t := ctx.Tree
	list, ok := t.PrevSiblingMatching(arrow, func(s NodeID) bool { return t.Kind(s) == VALUE_PARAMETER_LIST })
	if !ok {
		return
	}
	if _, ok := t.FindChild(list, VALUE_PARAMETER); ok {
		return
	}
	if l, ok := t.AncestorOfKind(arrow, LAMBDA_EXPRESSION); ok {
		if k := parentKind(t, l); k == WHEN_ENTRY || k == THEN || k == ELSE {
			return
		}
	}
	if b, ok := t.NextSiblingMatching(arrow, func(s NodeID) bool { return t.Kind(s) == BLOCK }); !ok || t.IsLeaf(b) {
		return
	}
	ctx.emitFix(fl, t.Start(arrow), "Arrow is redundant when parameter list is empty", func() []Edit {
		edits := []Edit{removeEdit(t, arrow)}
		if ws, ok := t.NextSibling(arrow); ok && t.IsWhiteSpace(ws) {
			edits = append(edits, removeEdit(t, ws))
		}
		return edits
	})
}

type parameterListWrapping struct {
	style  codeStyle
	ic     *indentConfig
	maxLen int
}

func (r *parameterListWrapping) visitNullableType(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	if t.KtColumn(n)-1+UTF16Len(t.Str(n)) <= r.maxLen {
		return
	}
	f, ok := t.FindChild(n, FUNCTION_TYPE)
	if !ok {
		return
	}
	l, ok := t.FindChild(f, VALUE_PARAMETER_LIST)
	if !ok {
		return
	}
	if _, ok := t.FindChild(l, VALUE_PARAMETER); !ok {
		return
	}
	if lpar, ok := t.FindChild(n, LPAR); ok {
		if l, ok := t.KtNextLeaf(lpar); !ok || !t.IsWhiteSpaceWithNewline(l) {
			ctx.emitFix(n, t.Start(lpar)+1, "Expected new line before function type as it does not fit on a single line", func() []Edit {
				return []Edit{upsertWhitespaceAfter(t, lpar, r.ic.childIndentOf(t, n))}
			})
		}
	}
	if rpar, ok := t.FindChild(n, RPAR); ok {
		if l, ok := t.KtPrevLeaf(rpar); !ok || !t.IsWhiteSpaceWithNewline(l) {
			ctx.emitFix(n, t.Start(rpar), "Expected new line after function type as it does not fit on a single line", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, rpar, r.ic.parentIndentOf(t, n))}
			})
		}
	}
}

func (r *parameterListWrapping) needToWrap(ctx *FileContext, n NodeID) bool {
	t := ctx.Tree
	official := r.style == styleKtlintOfficial
	if f, ok := t.FirstChild(n); ok {
		if s, ok := t.NextSibling(f); ok && t.Kind(s) == RPAR {
			return false
		}
	}
	partOfLiteral := parentKind(t, n) == FUNCTION_LITERAL
	if !official && partOfLiteral {
		return false
	}
	if official {
		for _, p := range childrenOfKind(t, n, VALUE_PARAMETER) {
			if ml, ok := t.FindChild(p, MODIFIER_LIST); ok {
				if _, ok := t.FindChild(ml, ANNOTATION_ENTRY); ok {
					return true
				}
			}
		}
		if partOfLiteral {
			start := t.FirstLeaf(n)
			p, _ := t.ParentOK(n)
			if l, ok := t.KtPrevCodeLeaf(p); ok && parentKind(t, l) == VALUE_ARGUMENT_LIST {
				if vl, ok := t.ParentOK(l); ok && parentKind(t, vl) == CALL_EXPRESSION {
					newline := false
					t.LeavesAfter(l, func(x NodeID) bool {
						if x == start {
							return false
						}
						if t.IsWhiteSpaceWithNewline(x) {
							newline = true
							return false
						}
						return true
					})
					if !newline {
						return false
					}
				}
			}
		}
	}
	return t.TextContains(n, '\n') || r.exceedsMaxLineLength(ctx, n)
}

func (r *parameterListWrapping) exceedsMaxLineLength(ctx *FileContext, n NodeID) bool {
	t := ctx.Tree
	stop, hasStop := NodeID(0), false
	if l, ok := t.KtNextLeafMatching(n, t.IsWhiteSpaceWithNewline); ok {
		stop, hasStop = t.KtNextLeaf(l)
	}
	// The UTF-16 length of the joined leaf texts .substringAfter('\n').substringBefore('\n'),
	// without joining: before counts up to the first newline, after from there to the second.
	before, after, newlines := 0, 0, 0
	for _, l := range ctx.lineLeaves(n) {
		if p, ok := t.KtPrevLeaf(l); ok == hasStop && (!ok || p == stop) {
			break
		}
		s := t.Str(l)
		for s != "" && newlines < 2 {
			i := strings.IndexByte(s, '\n')
			seg := s
			if i >= 0 {
				seg = s[:i]
			}
			if newlines == 0 {
				before += UTF16Len(seg)
			} else {
				after += UTF16Len(seg)
			}
			if i < 0 {
				break
			}
			newlines++
			s = s[i+1:]
		}
		if newlines >= 2 {
			break
		}
	}
	if newlines == 0 {
		return before > r.maxLen
	}
	return after > r.maxLen
}

func (r *parameterListWrapping) visitList(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	preceded := false
	if prev, ok := t.KtPrevLeafMatching(n, func(l NodeID) bool { return !t.IsWhiteSpace(l) }); ok {
		if t.Kind(prev) == DOC_COMMENT {
			preceded = true
		} else if l, ok := t.KtPrevLeaf(prev); ok && t.IsPartOfComment(l) {
			preceded = true
		}
	}
	if preceded {
		ctx.emit(n, t.Start(n), "Parameter list should not be preceded by a comment")
		return
	}
	if !r.needToWrap(ctx, n) {
		return
	}
	for c := range children(t, n) {
		switch t.Kind(c) {
		case LPAR:
			if parentKind(t, n) == FUNCTION_TYPE {
				continue
			}
			if ws, ok := t.KtPrevLeaf(n); ok && t.IsWhiteSpaceWithNewline(ws) {
				ctx.emitFix(n, t.Start(c), `Unnecessary newline before "("`, func() []Edit { return []Edit{removeEdit(t, ws)} })
			}
		case VALUE_PARAMETER, RPAR:
			msg := `Missing newline before ")"`
			if t.Kind(c) == VALUE_PARAMETER {
				msg = "Parameter should start on a newline"
			}
			indent := func() string {
				level := r.ic.indentLevelFrom(t.KtIndentWithoutNewline(n))
				if t.Kind(c) == VALUE_PARAMETER {
					level++
				}
				return "\n" + strings.Repeat(r.ic.indent, level)
			}
			p, ok := t.KtPrevLeaf(c)
			switch {
			case ok && t.IsWhiteSpaceWithNewline(p):
			case ok && t.IsWhiteSpace(p):
				ctx.emitFix(n, t.Start(c), msg, func() []Edit { return []Edit{replaceEdit(t, p, indent())} })
			default:
				ctx.emitFix(n, t.Start(c), msg, func() []Edit { return []Edit{insertAt(t.Start(c), indent())} })
			}
		}
	}
}
