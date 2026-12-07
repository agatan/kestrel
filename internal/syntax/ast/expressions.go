package ast

// Hand-written accessors of crates/kestrel_syntax/src/ast/expressions.rs (the rest is generated).

import "github.com/agatan/kestrel/internal/syntax"

func (x KtExpression) UnwrapParenthesesLabelsAndAnnotations(t *syntax.Tree) KtExpression {
	cur := x
	for {
		switch t.Kind(syntax.NodeID(cur)) {
		case syntax.PARENTHESIZED, syntax.LABELED_EXPRESSION, syntax.ANNOTATED_EXPRESSION:
			next, ok := childCast[KtExpression](t, syntax.NodeID(cur), canCastKtExpression)
			if !ok {
				return cur
			}
			cur = next
		default:
			return cur
		}
	}
}

func (x KtExpression) QualifiedExpressionForSelector(t *syntax.Tree) (KtQualifiedExpression, bool) {
	p, ok := t.ParentOK(syntax.NodeID(x))
	if !ok {
		return 0, false
	}
	parent, ok := AsKtQualifiedExpression(t, p)
	if !ok {
		return 0, false
	}
	if s, ok := parent.SelectorExpression(t); ok && s == x {
		return parent, true
	}
	return 0, false
}

func (x KtExpression) IsContractDescriptionCallPsiCheck(t *syntax.Tree) bool {
	switch t.Kind(syntax.NodeID(x)) {
	case syntax.CALL_EXPRESSION:
		c, ok := KtCallExpression(x).CalleeExpression(t)
		return ok && c.Text(t) == "contract"
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION, syntax.ERROR_SAFE_ACCESS_EXPRESSION:
		q := KtQualifiedExpression(x)
		s, ok := q.SelectorExpression(t)
		if !ok {
			return false
		}
		r, ok := q.ReceiverExpression(t)
		return ok && r.Text(t) == "kotlin.contracts" && s.IsContractDescriptionCallPsiCheck(t)
	}
	return false
}

func (x KtExpression) IsDeclaration(t *syntax.Tree) bool {
	return IsDeclarationKind(t.Kind(syntax.NodeID(x)))
}

func (x KtSimpleNameExpression) ReferencedNameElement(t *syntax.Tree) (syntax.NodeID, bool) {
	if t.Kind(syntax.NodeID(x)) == syntax.LABEL {
		return findChild(t, syntax.NodeID(x), func(k syntax.Kind) bool { return k != syntax.AT && !k.IsTrivia() })
	}
	return firstChildNode(t, syntax.NodeID(x))
}

func (x KtSimpleNameExpression) ReferencedName(t *syntax.Tree) string {
	e, ok := x.ReferencedNameElement(t)
	if !ok {
		return ""
	}
	return UnquoteIdentifierOrFieldReference(t.Str(e))
}

func (x KtSimpleNameExpression) ReferencedNameElementType(t *syntax.Tree) (syntax.Kind, bool) {
	e, ok := x.ReferencedNameElement(t)
	if !ok {
		return 0, false
	}
	return t.Kind(e), true
}

func (x KtSimpleNameExpression) OperationSignTokenType(t *syntax.Tree) (syntax.Kind, bool) {
	return x.ReferencedNameElementType(t)
}

func isValueOrLambdaArgument(k syntax.Kind) bool {
	return k == syntax.VALUE_ARGUMENT || k == syntax.LAMBDA_ARGUMENT
}

// ValueArguments: the arguments in parentheses, then the trailing lambdas.
func (x KtCallExpression) ValueArguments(t *syntax.Tree) Seq[KtValueArgument] {
	// A call has at most one VALUE_ARGUMENT_LIST, before its LAMBDA_ARGUMENTs.
	s := childrenCast[KtValueArgument](t, syntax.NodeID(x), isValueOrLambdaArgument)
	s.descend = syntax.VALUE_ARGUMENT_LIST
	return s
}

func (x KtQualifiedExpression) ReceiverExpression(t *syntax.Tree) (KtExpression, bool) {
	op, ok := x.OperationTokenNode(t)
	if !ok {
		return 0, false
	}
	return lastBeforeCast[KtExpression](t, op, canCastKtExpression)
}

func (x KtQualifiedExpression) SelectorExpression(t *syntax.Tree) (KtExpression, bool) {
	op, ok := x.OperationTokenNode(t)
	if !ok {
		return 0, false
	}
	return nextSiblingCast[KtExpression](t, op, canCastKtExpression)
}

func (x KtArrayAccessExpression) IndexExpressions(t *syntax.Tree) Seq[KtExpression] {
	i, ok := x.IndicesNode(t)
	if !ok {
		return Seq[KtExpression]{}
	}
	return childrenCast[KtExpression](t, syntax.NodeID(i), canCastKtExpression)
}

func (x KtDoubleColonExpression) ReceiverExpression(t *syntax.Tree) (KtExpression, bool) {
	first, ok := firstChild(t, syntax.NodeID(x))
	if !ok {
		return 0, false
	}
	return AsKtExpression(t, first)
}

func (x KtDoubleColonExpression) HasQuestionMarks(t *syntax.Tree) bool {
	for c, e := childrenRange(t, syntax.NodeID(x)); c < e; c = t.SubtreeEnd(c) {
		switch t.Kind(c) {
		case syntax.QUEST:
			return true
		case syntax.COLONCOLON:
			return false
		}
	}
	return false
}

func (x KtDoubleColonExpression) IsEmptyLhs(t *syntax.Tree) bool {
	cc, ok := x.FindColonColon(t)
	if !ok {
		return false
	}
	first, ok := firstChild(t, syntax.NodeID(x))
	return ok && first == cc
}

func (x KtDoubleColonExpression) CallableReference(t *syntax.Tree) (KtSimpleNameExpression, bool) {
	cc, ok := x.FindColonColon(t)
	if !ok {
		return 0, false
	}
	return nextSiblingCast[KtSimpleNameExpression](t, cc, canCastKtSimpleNameExpression)
}

func (x KtBinaryExpression) Left(t *syntax.Tree) (KtExpression, bool) {
	op, ok := x.OperationReference(t)
	if !ok {
		return 0, false
	}
	return lastBeforeCast[KtExpression](t, syntax.NodeID(op), canCastKtExpression)
}

func (x KtBinaryExpression) Right(t *syntax.Tree) (KtExpression, bool) {
	op, ok := x.OperationReference(t)
	if !ok {
		return 0, false
	}
	return nextSiblingCast[KtExpression](t, syntax.NodeID(op), canCastKtExpression)
}

// TryFlattenStringConcatenationArguments: the string templates of a `+` chain made only of
// string templates, left to right; false when the chain contains anything else.
func (x KtBinaryExpression) TryFlattenStringConcatenationArguments(t *syntax.Tree) ([]KtStringTemplateExpression, bool) {
	if op, ok := x.OperationToken(t); !ok || op != syntax.PLUS {
		return nil, false
	}
	input := []syntax.NodeID{syntax.NodeID(x)}
	var reversed []KtStringTemplateExpression
	for len(input) > 0 {
		node := input[len(input)-1]
		input = input[:len(input)-1]
		switch t.Kind(node) {
		case syntax.BINARY_EXPRESSION:
			b := KtBinaryExpression(node)
			if op, ok := b.OperationToken(t); !ok || op != syntax.PLUS {
				return nil, false
			}
			l, ok := b.Left(t)
			if !ok {
				return nil, false
			}
			r, ok := b.Right(t)
			if !ok {
				return nil, false
			}
			input = append(input, syntax.NodeID(l), syntax.NodeID(r))
		case syntax.STRING_TEMPLATE:
			reversed = append(reversed, KtStringTemplateExpression(node))
		default:
			return nil, false
		}
	}
	// The Rust version pushes to the front of a deque; reversing gives the same order.
	out := make([]KtStringTemplateExpression, len(reversed))
	for i, s := range reversed {
		out[len(reversed)-1-i] = s
	}
	return out, true
}

func (x KtIsExpression) IsNegated(t *syntax.Tree) bool {
	o, ok := x.OperationReference(t)
	if !ok {
		return false
	}
	k, ok := o.ReferencedNameElementType(t)
	return ok && k == syntax.NOT_IS
}

func (x KtUnaryExpression) BaseExpression(t *syntax.Tree) (KtExpression, bool) {
	op, ok := x.OperationReference(t)
	if !ok {
		return 0, false
	}
	if x.IsPrefix(t) {
		return nextSiblingCast[KtExpression](t, syntax.NodeID(op), canCastKtExpression)
	}
	return lastBeforeCast[KtExpression](t, syntax.NodeID(op), canCastKtExpression)
}

func (x KtStringTemplateExpression) HasInterpolation(t *syntax.Tree) bool {
	s := x.Entries(t)
	for e, ok := s.Next(); ok; e, ok = s.Next() {
		if e.IsWithExpression(t) {
			return true
		}
	}
	return false
}

func (x KtStringTemplateEntry) IsWithExpression(t *syntax.Tree) bool {
	k := t.Kind(syntax.NodeID(x))
	return k == syntax.LONG_STRING_TEMPLATE_ENTRY || k == syntax.SHORT_STRING_TEMPLATE_ENTRY
}

func (x KtWhenExpression) ElseExpression(t *syntax.Tree) (KtExpression, bool) {
	s := x.Entries(t)
	for e, ok := s.Next(); ok; e, ok = s.Next() {
		if e.IsElse(t) {
			return e.Expression(t)
		}
	}
	return 0, false
}

func (x KtWhenEntry) Conditions(t *syntax.Tree) Seq[KtWhenCondition] {
	return childrenCast[KtWhenCondition](t, syntax.NodeID(x), canCastKtWhenCondition)
}

// KtWhenCondition is KtWhenConditionWithExpression (WHEN_CONDITION_EXPRESSION),
// KtWhenConditionInRange (WHEN_CONDITION_IN_RANGE) or KtWhenConditionIsPattern
// (WHEN_CONDITION_IS_PATTERN); the node kind tells which.
type KtWhenCondition syntax.NodeID

func canCastKtWhenCondition(k syntax.Kind) bool {
	return k == syntax.WHEN_CONDITION_EXPRESSION || k == syntax.WHEN_CONDITION_IN_RANGE || k == syntax.WHEN_CONDITION_IS_PATTERN
}

func AsKtWhenCondition(t *syntax.Tree, n syntax.NodeID) (KtWhenCondition, bool) {
	return KtWhenCondition(n), canCastKtWhenCondition(t.Kind(n))
}

func (x KtWhenCondition) Node() syntax.NodeID { return syntax.NodeID(x) }

func isNotOperationReferenceExpression(k syntax.Kind) bool {
	return k != syntax.OPERATION_REFERENCE && canCastKtExpression(k)
}

// Expression is the condition expression (WithExpression) or the range (InRange).
func (x KtWhenCondition) Expression(t *syntax.Tree) (KtExpression, bool) {
	if t.Kind(syntax.NodeID(x)) == syntax.WHEN_CONDITION_IS_PATTERN {
		return 0, false
	}
	return childCast[KtExpression](t, syntax.NodeID(x), isNotOperationReferenceExpression)
}

func (x KtWhenCondition) IsNegated(t *syntax.Tree) bool {
	switch t.Kind(syntax.NodeID(x)) {
	case syntax.WHEN_CONDITION_IN_RANGE:
		o, ok := x.OperationReference(t)
		if !ok {
			return false
		}
		k, ok := o.ReferencedNameElementType(t)
		return ok && k == syntax.NOT_IN
	case syntax.WHEN_CONDITION_IS_PATTERN:
		return hasChild(t, syntax.NodeID(x), syntax.NOT_IS)
	}
	return false
}

func (x KtCatchClause) CatchParameter(t *syntax.Tree) (KtParameter, bool) {
	l, ok := x.ParameterList(t)
	if !ok {
		return 0, false
	}
	return l.Parameters(t).First()
}
