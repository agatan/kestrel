package lint

import (
	"iter"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// PSI-style helpers over the flat syntax tree used by the rules: the needed part of psi.rs.

func children(t *Tree, id NodeID) iter.Seq[NodeID] {
	return func(yield func(NodeID) bool) {
		for c, e := id+1, t.SubtreeEnd(id); c < e; c = t.SubtreeEnd(c) {
			if !yield(c) {
				return
			}
		}
	}
}

func childrenOfKind(t *Tree, id NodeID, kind Kind) []NodeID {
	var out []NodeID
	for c := range children(t, id) {
		if t.Kind(c) == kind {
			out = append(out, c)
		}
	}
	return out
}

var expressionKinds = NewKindSet(NULL, BOOLEAN_CONSTANT, FLOAT_CONSTANT, CHARACTER_CONSTANT, INTEGER_CONSTANT,
	STRING_TEMPLATE, PARENTHESIZED, RETURN, THROW, CONTINUE, BREAK, IF, TRY, FOR, WHILE, DO_WHILE, BLOCK,
	LAMBDA_EXPRESSION, ANNOTATED_EXPRESSION, REFERENCE_EXPRESSION, ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION,
	OPERATION_REFERENCE, LABEL, THIS_EXPRESSION, SUPER_EXPRESSION, BINARY_EXPRESSION, BINARY_WITH_TYPE,
	IS_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, LABELED_EXPRESSION, CALL_EXPRESSION,
	ARRAY_ACCESS_EXPRESSION, DOT_QUALIFIED_EXPRESSION, CALLABLE_REFERENCE_EXPRESSION, CLASS_LITERAL_EXPRESSION,
	SAFE_ACCESS_EXPRESSION, OBJECT_LITERAL, WHEN, COLLECTION_LITERAL_EXPRESSION, FUNCTION_LITERAL, CLASS,
	OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, DESTRUCTURING_DECLARATION)

// isExpression: KtExpression kinds.
func isExpression(k Kind) bool { return expressionKinds.Contains(k) }

var declarationKinds = NewKindSet(CLASS, OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, DESTRUCTURING_DECLARATION,
	ENUM_ENTRY, CLASS_INITIALIZER, SCRIPT_INITIALIZER, SECONDARY_CONSTRUCTOR, PRIMARY_CONSTRUCTOR,
	PROPERTY_ACCESSOR, VALUE_PARAMETER, TYPE_PARAMETER, DESTRUCTURING_DECLARATION_ENTRY, FUNCTION_LITERAL)

// isDeclaration: KtDeclaration kinds.
func isDeclaration(k Kind) bool { return declarationKinds.Contains(k) }

// unquote strips backticks like KtPsiUtil.unquoteIdentifier.
func unquote(s string) string {
	if len(s) >= 2 && s[0] == '`' && s[len(s)-1] == '`' {
		return s[1 : len(s)-1]
	}
	return s
}

func firstExpressionChild(t *Tree, id NodeID) (NodeID, bool) {
	for c := range children(t, id) {
		if isExpression(t.Kind(c)) {
			return c, true
		}
	}
	return 0, false
}

// strictParentOfKinds is the closest proper ancestor of one of kinds.
func strictParentOfKinds(t *Tree, id NodeID, kinds ...Kind) (NodeID, bool) {
	for a, ok := t.ParentOK(id); ok; a, ok = t.ParentOK(a) {
		for _, k := range kinds {
			if t.Kind(a) == k {
				return a, true
			}
		}
	}
	return 0, false
}

func hasModifier(t *Tree, id NodeID, kind Kind) bool { return t.HasModifier(id, kind) }

func isPublic(t *Tree, id NodeID) bool {
	return !hasModifier(t, id, PRIVATE_KEYWORD) && !hasModifier(t, id, PROTECTED_KEYWORD) && !hasModifier(t, id, INTERNAL_KEYWORD)
}

// annotationEntries of a declaration's modifier list (or of an annotated expression).
func annotationEntries(t *Tree, id NodeID) []NodeID {
	holder, ok := id, t.Kind(id) == ANNOTATED_EXPRESSION
	if !ok {
		holder, ok = t.FindChild(id, MODIFIER_LIST)
	}
	var out []NodeID
	if !ok {
		return out
	}
	for c := range children(t, holder) {
		switch t.Kind(c) {
		case ANNOTATION_ENTRY:
			out = append(out, c)
		case ANNOTATION:
			out = append(out, childrenOfKind(t, c, ANNOTATION_ENTRY)...)
		}
	}
	return out
}

// name is KtNamedDeclaration.name (the unquoted identifier).
func name(t *Tree, id NodeID) (string, bool) {
	i, ok := t.FindChild(id, IDENTIFIER)
	if !ok {
		return "", false
	}
	return unquote(t.Str(i)), true
}

func valueParameterList(t *Tree, id NodeID) (NodeID, bool) {
	switch t.Kind(id) {
	case CLASS:
		pc, ok := t.FindChild(id, PRIMARY_CONSTRUCTOR)
		if !ok {
			return 0, false
		}
		return t.FindChild(pc, VALUE_PARAMETER_LIST)
	case LAMBDA_EXPRESSION:
		fl, ok := t.FindChild(id, FUNCTION_LITERAL)
		if !ok {
			return 0, false
		}
		return t.FindChild(fl, VALUE_PARAMETER_LIST)
	}
	return t.FindChild(id, VALUE_PARAMETER_LIST)
}

func valueParameters(t *Tree, id NodeID) []NodeID {
	l, ok := valueParameterList(t, id)
	if !ok {
		return nil
	}
	return childrenOfKind(t, l, VALUE_PARAMETER)
}

// valueArguments: the arguments in parentheses, then the lambda arguments.
func valueArguments(t *Tree, call NodeID) []NodeID {
	var out []NodeID
	if l, ok := t.FindChild(call, VALUE_ARGUMENT_LIST); ok {
		out = childrenOfKind(t, l, VALUE_ARGUMENT)
	}
	return append(out, childrenOfKind(t, call, LAMBDA_ARGUMENT)...)
}

// bodyExpression is bodyExpression of functions, accessors, initializers and lambdas.
func bodyExpression(t *Tree, id NodeID) (NodeID, bool) {
	switch t.Kind(id) {
	case FUNCTION_LITERAL, CLASS_INITIALIZER, SECONDARY_CONSTRUCTOR:
		return t.FindChild(id, BLOCK)
	case LAMBDA_EXPRESSION:
		f, ok := t.FindChild(id, FUNCTION_LITERAL)
		if !ok {
			return 0, false
		}
		return t.FindChild(f, BLOCK)
	}
	if eq, ok := t.FindChild(id, EQ); ok {
		for c, ok := t.NextSibling(eq); ok; c, ok = t.NextSibling(c) {
			if isExpression(t.Kind(c)) {
				return c, true
			}
		}
		return 0, false
	}
	return t.FindChild(id, BLOCK)
}

func classBody(t *Tree, id NodeID) (NodeID, bool) { return t.FindChild(id, CLASS_BODY) }

func secondaryConstructors(t *Tree, class NodeID) []NodeID {
	b, ok := classBody(t, class)
	if !ok {
		return nil
	}
	return childrenOfKind(t, b, SECONDARY_CONSTRUCTOR)
}

func isInterface(t *Tree, class NodeID) bool {
	_, ok := t.FindChild(class, INTERFACE_KEYWORD)
	return ok
}

func isCompanion(t *Tree, object NodeID) bool {
	return t.Kind(object) == OBJECT_DECLARATION && hasModifier(t, object, COMPANION_KEYWORD)
}

func isObjectLiteral(t *Tree, object NodeID) bool {
	p, ok := t.ParentOK(object)
	return t.Kind(object) == OBJECT_DECLARATION && ok && t.Kind(p) == OBJECT_LITERAL
}

// childExpression is the first expression child of id's child of kind (THEN, ELSE, BODY).
func childExpression(t *Tree, id NodeID, kind Kind) (NodeID, bool) {
	c, ok := t.FindChild(id, kind)
	if !ok {
		return 0, false
	}
	return firstExpressionChild(t, c)
}

func ifThen(t *Tree, n NodeID) (NodeID, bool)   { return childExpression(t, n, THEN) }
func ifElse(t *Tree, n NodeID) (NodeID, bool)   { return childExpression(t, n, ELSE) }
func loopBody(t *Tree, n NodeID) (NodeID, bool) { return childExpression(t, n, BODY) }
