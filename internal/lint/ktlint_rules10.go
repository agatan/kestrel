package lint

// ktlint rules, part 10 (see ktlint_rules1.go).

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

var chainableExpression = NewKindSet(ARRAY_ACCESS_EXPRESSION, BINARY_WITH_TYPE, CALL_EXPRESSION, DOT_QUALIFIED_EXPRESSION, IF,
	IS_EXPRESSION, OBJECT_LITERAL, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, REFERENCE_EXPRESSION, SAFE_ACCESS_EXPRESSION, TRY, WHEN)

type multilineExpressionWrapping struct {
	ic          *indentConfig
	bodyDefault bool
}

func (r *multilineExpressionWrapping) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, kind := range []Kind{ARRAY_ACCESS_EXPRESSION, BINARY_WITH_TYPE, CALL_EXPRESSION, DOT_QUALIFIED_EXPRESSION, IF, IS_EXPRESSION,
		OBJECT_LITERAL, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, REFERENCE_EXPRESSION, SAFE_ACCESS_EXPRESSION, TRY, WHEN} {
		for _, n := range ctx.Nodes(kind) {
			pk := parentKind(t, n)
			spread := false
			if l, ok := t.KtPrevCodeLeaf(n); ok && t.Kind(l) == MUL && pk == VALUE_ARGUMENT {
				spread = true
			}
			rhs := false
			if pk == BINARY_EXPRESSION {
				if s, ok := t.PrevCodeSibling(n); ok && t.Kind(s) == OPERATION_REFERENCE {
					rhs = true
				}
			}
			if !spread && (!chainableExpression.Contains(pk) || rhs) {
				r.visit(ctx, n)
			}
		}
	}
	for _, n := range ctx.Nodes(BINARY_EXPRESSION) {
		if parentKind(t, n) != BINARY_EXPRESSION {
			r.visit(ctx, n)
		}
	}
}

func (r *multilineExpressionWrapping) visit(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	// containsWhitespaceWithNewline
	last := t.LastLeaf(n)
	contains := false
	t.LeavesForwardsIncludingSelf(t.FirstLeaf(n), func(l NodeID) bool {
		if l == last {
			return false
		}
		if t.IsWhiteSpaceWithNewline(l) || (t.Kind(l) == REGULAR_STRING_PART && strings.HasPrefix(t.Str(l), "\n")) {
			contains = true
			return false
		}
		return true
	})
	if !contains || !r.needToWrap(t, n) {
		return
	}
	prev, ok := t.KtPrevLeafMatching(n, func(l NodeID) bool { return !t.IsPartOfComment(l) })
	if !ok || t.IsWhiteSpaceWithNewline(prev) {
		return
	}
	ctx.emitFix(n, t.Start(n), "A multiline expression should start on a new line", func() []Edit {
		indent := r.ic.siblingIndentOf(t, n)
		edits := []Edit{upsertWhitespaceBefore(t, n, indent)}
		after, ok := t.KtNextLeafMatching(t.LastLeaf(n), func(l NodeID) bool { return !t.IsWhiteSpaceWithoutNewline(l) && !t.IsPartOfComment(l) })
		if ok && !t.IsWhiteSpaceWithNewline(after) {
			pk := parentKind(t, after)
			switch {
			case pk == OPERATION_REFERENCE:
			case t.Kind(after) == COMMA && (pk == VALUE_ARGUMENT_LIST || pk == VALUE_PARAMETER_LIST):
				if x, ok := t.KtNextLeaf(after); ok {
					edits = append(edits, upsertWhitespaceBefore(t, x, indent))
				}
			default:
				edits = append(edits, upsertWhitespaceBefore(t, after, indent))
			}
		}
		return edits
	})
}

func (r *multilineExpressionWrapping) needToWrap(t *Tree, n NodeID) bool {
	if r.isValueInAnAssignment(t, n) || parentKind(t, n) == VALUE_ARGUMENT {
		return true
	}
	// isLambdaExpression
	if b, ok := t.ParentOK(n); ok && t.Kind(b) == BLOCK {
		if f, ok := t.FirstChild(b); ok && f == n {
			if fl, ok := t.ParentOK(b); ok && t.Kind(fl) == FUNCTION_LITERAL && parentKind(t, fl) == LAMBDA_EXPRESSION {
				return true
			}
		}
	}
	l, ok := t.KtPrevCodeLeaf(n)
	return ok && t.Kind(l) == ARROW
}

func (r *multilineExpressionWrapping) isValueInAnAssignment(t *Tree, n NodeID) bool {
	prev, ok := t.PrevCodeSibling(n)
	if !ok || (t.Kind(prev) != EQ && t.Kind(prev) != OPERATION_REFERENCE) {
		return false
	}
	parentIsFun := parentKind(t, prev) == FUN
	if r.bodyDefault && parentIsFun {
		return false
	}
	if f, ok := t.FirstChild(prev); t.Kind(prev) == OPERATION_REFERENCE && ok && t.Kind(f) == ELVIS {
		return false
	}
	if parentIsFun {
		if rp, ok := t.KtPrevCodeLeaf(prev); ok && t.Kind(rp) == RPAR {
			if l, ok := t.KtPrevLeaf(rp); ok && t.IsWhiteSpaceWithNewline(l) {
				return false
			}
		}
	}
	return true
}

type binaryExpressionWrapping struct {
	ic     *indentConfig
	maxLen int
}

func (r *binaryExpressionWrapping) lineLengthUntil(ctx *FileContext, n NodeID, last NodeID, hasLast bool) int {
	t := ctx.Tree
	leaves := ctx.lineLeaves(n)
	if !hasLast {
		return t.LineLength(leaves)
	}
	end := len(leaves)
	for i, l := range leaves {
		if p, ok := t.KtPrevLeaf(l); ok && p == last {
			end = i
			break
		}
	}
	return t.LineLength(leaves[:end])
}

func (r *binaryExpressionWrapping) exceeds(ctx *FileContext, n NodeID) bool {
	t := ctx.Tree
	return r.lineLengthUntil(ctx, n, t.LastLeaf(n), true) > r.maxLen
}

func (r *binaryExpressionWrapping) Check(ctx *FileContext) {
	if r.maxLen == maxLineLengthOff {
		return
	}
	if !ctx.hasLineLongerThan(r.maxLen) {
		return
	}
	for _, n := range ctx.Nodes(BINARY_EXPRESSION) {
		r.visit(ctx, n)
	}
}

func (r *binaryExpressionWrapping) visit(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	pk := parentKind(t, n)
	if pk == PROPERTY || pk == FUN {
		if eq, ok := t.PrevSiblingMatching(n, func(s NodeID) bool { return t.Kind(s) == EQ }); ok && t.NoNewlineInClosedRange(eq, t.FirstLeaf(n)) &&
			r.maxLen < r.lineLengthUntil(ctx, n, 0, false) {
			ctx.emitFix(n, t.Start(n), "Line is exceeding max line length. Break line between assignment and expression", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, n, r.ic.childIndentOf(t, n))}
			})
		}
	}
	if pk == VALUE_ARGUMENT {
		if p, ok := t.KtPrevLeaf(n); !(ok && t.IsWhiteSpaceWithNewline(p)) && r.exceeds(ctx, n) {
			ctx.emitFix(n, t.Start(n), "Line is exceeding max line length. Break line before expression", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, n, r.ic.childIndentOf(t, n))}
			})
		}
	}
	for c := range children(t, n) {
		if !t.IsLeaf(c) || !t.IsCode(c) {
			if t.Kind(c) == CALL_EXPRESSION && r.exceeds(ctx, c) {
				r.visitCall(ctx, n, c)
			}
			break
		}
	}
	partOfCondition := false
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == CONDITION {
		if l, ok := t.KtNextLeafMatching(t.LastLeaf(p), t.IsWhiteSpaceWithNewline); ok {
			if pl, ok := t.KtPrevLeaf(l); ok && r.exceeds(ctx, pl) {
				partOfCondition = true
			}
		}
	}
	if lc, ok := t.LastChild(n); (ok && r.exceeds(ctx, lc)) || partOfCondition {
		if op, ok := t.FindChild(n, OPERATION_REFERENCE); ok {
			r.visitOperation(ctx, n, op)
		}
	}
}

func (r *binaryExpressionWrapping) visitCall(ctx *FileContext, binary, call NodeID) {
	t := ctx.Tree
	a, ok := t.FindChild(call, LAMBDA_ARGUMENT)
	if !ok {
		return
	}
	l, ok := t.FindChild(a, LAMBDA_EXPRESSION)
	if !ok {
		return
	}
	fl, ok := t.FindChild(l, FUNCTION_LITERAL)
	if !ok {
		return
	}
	if lbrace, ok := t.FindChild(fl, LBRACE); ok {
		ctx.emitFix(binary, t.Start(lbrace)+1, "Newline expected after '{'", func() []Edit {
			return []Edit{upsertWhitespaceAfter(t, lbrace, r.ic.childIndentOf(t, fl))}
		})
	}
	if rbrace, ok := t.FindChild(fl, RBRACE); ok {
		ctx.emitFix(binary, t.Start(rbrace), "Newline expected before '}'", func() []Edit {
			return []Edit{upsertWhitespaceBefore(t, rbrace, r.ic.siblingIndentOf(t, binary))}
		})
	}
}

func (r *binaryExpressionWrapping) visitOperation(ctx *FileContext, binary, op NodeID) {
	t := ctx.Tree
	if x, ok := t.NextSibling(op); ok && t.IsWhiteSpaceWithNewline(x) {
		return
	}
	if _, ok := t.AncestorOfKind(op, LONG_STRING_TEMPLATE_ENTRY); ok {
		return
	}
	if f, ok := t.FirstChild(op); ok && t.Kind(f) == ELVIS {
		if w, ok := t.KtPrevLeafMatching(op, t.IsWhiteSpace); ok && !t.IsWhiteSpaceWithNewline(w) {
			ctx.emitFix(binary, t.Start(op), "Line is exceeding max line length. Break line before '?:'", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, op, r.ic.childIndentOf(t, op))}
			})
		}
	} else if x, ok := t.NextSibling(op); ok {
		ctx.emitFix(binary, t.Start(x), "Line is exceeding max line length. Break line after '"+t.Str(op)+"' in binary expression", func() []Edit {
			return []Edit{upsertWhitespaceBefore(t, x, r.ic.childIndentOf(t, op))}
		})
	}
}

func init() {
	register("MultilineExpressionWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return &multilineExpressionWrapping{ic: indentConfigFrom(cfg), bodyDefault: strings.ToLower(cfg.String("functionBodyExpressionWrapping", "multiline")) == "default"}, nil
	})
	register("BinaryExpressionWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return &binaryExpressionWrapping{ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg)}, nil
	})
}
