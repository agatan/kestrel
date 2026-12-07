package lint

// The detekt style rules without type resolution, part 11: UnnecessaryParentheses (see
// rules_style1.go), with a port of KtPsiUtil.areParenthesesNecessary / getPriority and
// BinaryOperationPrecedence from the Kotlin compiler (Copyright JetBrains s.r.o. and Kotlin
// Programming Language contributors, Apache License 2.0). Modified: translated to Rust, then Go.

import (
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// precedence is BinaryOperationPrecedence (-1: none).
type precedence int

const (
	precAs precedence = iota
	precMultiplicative
	precAdditive
	precRange
	precInfix
	precElvis
	precInOrIs
	precComparison
	precEquality
	precConjunction
	precDisjunction
	precAssignment
	precNone precedence = -1
)

func binaryPrecedence(op Kind) precedence {
	switch op {
	case AS_KEYWORD, AS_SAFE:
		return precAs
	case MUL, DIV, PERC:
		return precMultiplicative
	case PLUS, MINUS:
		return precAdditive
	case RANGE, RANGE_UNTIL:
		return precRange
	case IDENTIFIER:
		return precInfix
	case ELVIS:
		return precElvis
	case IN_KEYWORD, NOT_IN, IS_KEYWORD, NOT_IS:
		return precInOrIs
	case LT, GT, LTEQ, GTEQ:
		return precComparison
	case EQEQ, EXCLEQ, EQEQEQ, EXCLEQEQEQ:
		return precEquality
	case ANDAND:
		return precConjunction
	case OROR:
		return precDisjunction
	case EQ, PLUSEQ, MINUSEQ, MULTEQ, DIVEQ, PERCEQ:
		return precAssignment
	}
	return precNone
}

// isUnclearPrecedence is detekt's childToUnclearPrecedenceParentsMapping.
func isUnclearPrecedence(child, parent precedence) bool {
	switch child {
	case precElvis:
		return parent == precEquality || parent == precComparison || parent == precInOrIs
	case precInfix:
		return parent == precElvis || parent == precInfix
	case precMultiplicative:
		return parent == precAdditive || parent == precRange || parent == precElvis
	case precAdditive:
		return parent == precRange || parent == precElvis
	case precConjunction:
		return parent == precDisjunction
	}
	return false
}

func isAssignmentOp(op Kind) bool {
	switch op {
	case EQ, PLUSEQ, MINUSEQ, MULTEQ, DIVEQ, PERCEQ:
		return true
	}
	return false
}

// binaryOp is detekt's PsiElement.binaryOp() (0: none).
func binaryOp(t *Tree, e NodeID) Kind {
	switch t.Kind(e) {
	case BINARY_EXPRESSION:
		if op := operationToken(t, e); !isAssignmentOp(op) {
			return op
		}
	case BINARY_WITH_TYPE, IS_EXPRESSION:
		return operationToken(t, e)
	}
	return 0
}

// upDeparenthesize is KtPsiUtil.deparenthesize (none when a wrapper has no base expression).
func upDeparenthesize(t *Tree, e NodeID) NodeID {
	for {
		switch t.Kind(e) {
		case ANNOTATED_EXPRESSION, LABELED_EXPRESSION:
			e = lastExpressionChild(t, e)
		case PARENTHESIZED:
			e = firstExpressionChild(t, e)
		default:
			return e
		}
		if e == none {
			return none
		}
	}
}

const maxPriority = 15

func isStatementExpression(k Kind) bool {
	switch k {
	case BLOCK, BREAK, CONTINUE, FOR, WHILE, DO_WHILE, RETURN, THROW, SUPER_EXPRESSION, FINALLY, CLASS_INITIALIZER, SCRIPT_INITIALIZER:
		return true
	}
	return isNamedDeclaration(k)
}

func isKtExpression(k Kind) bool { return isExpression(k) || isDeclaration(k) || k == SCRIPT }

// getOperation is KtPsiUtil.getOperation (0: none).
func getOperation(t *Tree, e NodeID) Kind {
	switch t.Kind(e) {
	case DOT_QUALIFIED_EXPRESSION:
		return DOT
	case SAFE_ACCESS_EXPRESSION:
		return SAFE_ACCESS
	case BINARY_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, BINARY_WITH_TYPE, IS_EXPRESSION:
		return operationToken(t, e)
	}
	return 0
}

// getPriority is KtPsiUtil.getPriority.
func getPriority(t *Tree, e NodeID) int {
	k := t.Kind(e)
	switch k {
	case SUPER_EXPRESSION:
		return maxPriority
	case POSTFIX_EXPRESSION, DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION, CALL_EXPRESSION, ARRAY_ACCESS_EXPRESSION,
		CALLABLE_REFERENCE_EXPRESSION, CLASS_LITERAL_EXPRESSION:
		return maxPriority - 1
	case PREFIX_EXPRESSION, LABELED_EXPRESSION, IF:
		return maxPriority - 2
	}
	if op := getOperation(t, e); op != 0 {
		if p := binaryPrecedence(op); p != precNone {
			return maxPriority - 3 - int(p)
		}
	}
	if isDeclaration(k) || k == SCRIPT || isStatementExpression(k) {
		return 0
	}
	return maxPriority
}

// areParenthesesNecessary is KtPsiUtil.areParenthesesNecessary(inner, currentInner, parent).
func areParenthesesNecessary(t *Tree, inner, currentInner, par NodeID) bool {
	ik, pk := t.Kind(inner), t.Kind(par)
	switch {
	case pk == DELEGATED_SUPER_TYPE_ENTRY:
		return true
	case pk == PARENTHESIZED || ik == PARENTHESIZED, pk == PACKAGE_DIRECTIVE, pk == WHEN || ik == WHEN, pk == COLLECTION_LITERAL_EXPRESSION:
		return false
	}
	if ik == IF {
		if pk == DOT_QUALIFIED_EXPRESSION || pk == SAFE_ACCESS_EXPRESSION {
			return true
		}
		end := t.End(currentInner)
		for c, ok := par, true; ok; c, ok = t.ParentOK(c) {
			k := t.Kind(c)
			if k == BLOCK || isDeclaration(k) || isStatementExpression(k) || k == KT_FILE || k == SCRIPT {
				break
			}
			if t.End(c) != end {
				// Guarded by parentheses: no extra ones are needed.
				return k != PARENTHESIZED && k != VALUE_ARGUMENT_LIST
			}
		}
	}
	if ik == LAMBDA_EXPRESSION {
		prev := prevSibling(t, currentInner)
		for prev != none && t.Kind(prev).IsTrivia() {
			prev = prevSibling(t, prev)
		}
		if prev != none && endWithParenthesisOrCallExpression(t, prev) {
			return true
		}
	}
	if pk == CALL_EXPRESSION && calleeExpression(t, par) == currentInner {
		target := inner
		if ik == DOT_QUALIFIED_EXPRESSION {
			if s := selectorExpression(t, inner); s != none {
				target = s
			}
		}
		tk := t.Kind(target)
		switch tk {
		case REFERENCE_EXPRESSION, OPERATION_REFERENCE, LABEL, ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION:
			return false
		}
		if q := parent(t, par); q != none && (t.Kind(q) == DOT_QUALIFIED_EXPRESSION || t.Kind(q) == SAFE_ACCESS_EXPRESSION) && selectorExpression(t, q) == par {
			return true
		}
		if tk == CALL_EXPRESSION && valueArgumentList(t, par) == none {
			return true
		}
		return !(tk == THIS_EXPRESSION || tk == ARRAY_ACCESS_EXPRESSION || tk == STRING_TEMPLATE || tk == CALL_EXPRESSION || constantKinds.Contains(tk))
	}
	if pk == VALUE_ARGUMENT {
		// a(___, d > (e + f)): keep (b < c) from parsing `< c, d >` as type arguments.
		nextExpr := none
		for s := nextSibling(t, par); s != none; s = nextSibling(t, s) {
			if t.Kind(s) == VALUE_ARGUMENT {
				nextExpr = argumentExpression(t, s)
				break
			}
		}
		if ik == BINARY_EXPRESSION && operationToken(t, inner) == LT && nextExpr != none && t.Kind(nextExpr) == BINARY_EXPRESSION && operationToken(t, nextExpr) == GT {
			return true
		}
	}
	innerOp := getOperation(t, inner)
	if ik == BINARY_EXPRESSION {
		// '(x operator return [...]) operator ...'
		if r := binaryRight(t, inner); pk == BINARY_EXPRESSION && r != none && t.Kind(r) == RETURN {
			return true
		}
		// '(x operator y)'
		nonControlContainer := pk == CONDITION || pk == LOOP_RANGE || pk == LABEL_QUALIFIER || pk == INDICES
		if innerOp != ELVIS && pk != VALUE_ARGUMENT && pk != VALUE_PARAMETER && pk != LONG_STRING_TEMPLATE_ENTRY && !nonControlContainer &&
			isKeepBinaryExpressionParenthesized(t, inner) {
			return true
		}
	}
	if !isKtExpression(pk) {
		return false
	}
	parentOp := getOperation(t, par)
	if pk == RETURN && (ik == LABELED_EXPRESSION || ik == ANNOTATED_EXPRESSION) {
		return true
	}
	if ik == BINARY_WITH_TYPE && parentOp == LT {
		return true
	}
	if pk == LABELED_EXPRESSION {
		return false
	}
	rightOfParent := func() bool { return binaryRight(t, par) == currentInner }
	if pk == BINARY_EXPRESSION && parentOp == ELVIS && ik != BINARY_EXPRESSION && rightOfParent() {
		return false
	}
	if pk == BINARY_EXPRESSION && parentOp == EQ && ik == FUN && rightOfParent() {
		return false
	}
	ip, pp := getPriority(t, inner), getPriority(t, par)
	if ip == pp {
		if pk == BINARY_EXPRESSION {
			if innerOp == ANDAND || innerOp == OROR {
				return false
			}
			return rightOfParent()
		}
		if pk == PREFIX_EXPRESSION && ik == PREFIX_EXPRESSION {
			switch parentOp {
			case PLUS:
				return innerOp == PLUS || innerOp == PLUSPLUS
			case MINUS:
				return innerOp == MINUS || innerOp == MINUSMINUS
			}
		}
		return false
	}
	return ip < pp
}

// endWithParenthesisOrCallExpression is KtPsiUtil.endWithParenthesisOrCallExpression.
func endWithParenthesisOrCallExpression(t *Tree, e NodeID) bool {
	if strings.HasSuffix(t.Str(e), ")") || t.Kind(e) == CALL_EXPRESSION {
		return true
	}
	cs := psiChildren(t, e)
	return len(cs) > 0 && endWithParenthesisOrCallExpression(t, cs[len(cs)-1])
}

// isKeepBinaryExpressionParenthesized: a line break before the operation (here or in a nested
// binary operand).
func isKeepBinaryExpressionParenthesized(t *Tree, e NodeID) bool {
	for c := range children(t, e) {
		if t.Kind(c) == WHITE_SPACE && strings.Contains(t.Str(c), "\n") {
			return true
		}
		if t.Kind(c) == OPERATION_REFERENCE {
			break
		}
	}
	nested := func(s NodeID) bool {
		return s != none && t.Kind(s) == BINARY_EXPRESSION && isKeepBinaryExpressionParenthesized(t, s)
	}
	return nested(binaryRight(t, e)) || nested(binaryLeft(t, e))
}

func init() {
	register("UnnecessaryParentheses", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowUnclear := cfg.Bool("allowForUnclearPrecedence", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, e := range ctx.Nodes(PARENTHESIZED) {
				inner := firstExpressionChild(t, e)
				p, ok := t.ParentOK(e)
				if inner == none || !ok || t.Kind(p) == DELEGATED_SUPER_TYPE_ENTRY {
					continue
				}
				if areParenthesesNecessary(t, inner, e, p) {
					continue
				}
				if allowUnclear && (binaryPrecedenceUnclearWithParent(t, inner) || unaryPrecedenceUnclear(t, inner, p) || floatWithoutIntegerPartAroundRange(t, e, inner, p)) {
					continue
				}
				replacement := "null"
				if d := upDeparenthesize(t, e); d != none {
					replacement = t.Str(d)
				}
				ctx.Report(e, "Parentheses in "+t.Str(e)+" are unnecessary and can be replaced with: "+replacement)
			}
		}), nil
	})
}

func binaryPrecedenceUnclearWithParent(t *Tree, inner NodeID) bool {
	innerOp := binaryOp(t, inner)
	if innerOp == 0 {
		return false
	}
	// firstNonParenParent()
	outer, found := NodeID(0), false
	for a := range ancestors(t, inner) {
		if t.Kind(a) != PARENTHESIZED {
			outer, found = a, true
			break
		}
	}
	if !found {
		return false
	}
	outerOp := binaryOp(t, outer)
	if outerOp == 0 {
		return false
	}
	c, p := binaryPrecedence(innerOp), binaryPrecedence(outerOp)
	return c != precNone && p != precNone && isUnclearPrecedence(c, p)
}

func unaryPrecedenceUnclear(t *Tree, inner, p NodeID) bool {
	if t.Kind(p) != PREFIX_EXPRESSION {
		return false
	}
	op := operationToken(t, p)
	if (op == PLUSPLUS || op == MINUSMINUS) && t.Kind(inner) == DOT_QUALIFIED_EXPRESSION {
		if r := receiverExpression(t, inner); r != none && constantKinds.Contains(t.Kind(r)) {
			return false
		}
	}
	switch op {
	case PLUS, MINUS, EXCL, PLUSPLUS, MINUSMINUS:
		return true
	}
	return false
}

func floatWithoutIntegerPartAroundRange(t *Tree, e, inner, p NodeID) bool {
	return t.Kind(p) == BINARY_EXPRESSION && operationToken(t, p) == RANGE && t.Kind(inner) == FLOAT_CONSTANT &&
		binaryRight(t, p) == e && strings.HasPrefix(t.Str(inner), ".")
}
