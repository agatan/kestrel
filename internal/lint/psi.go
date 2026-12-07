package lint

// PSI-style helpers over the flat syntax tree used by the rules: the port of psi.rs.
//
// Convention: a helper that finds a node returns none (0, the root) when there is none. The
// root is never the answer of these helpers (they find children, parents of non-file nodes, or
// expressions), so 0 is free as "absent", and rules read like the Kotlin they port
// (`if then := ifThen(t, n); then != none`).

import (
	"iter"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

const none NodeID = 0

func children(t *Tree, id NodeID) iter.Seq[NodeID] {
	return func(yield func(NodeID) bool) {
		for c, e := id+1, t.SubtreeEnd(id); c < e; c = t.SubtreeEnd(c) {
			if !yield(c) {
				return
			}
		}
	}
}

// codeChildren are the children that are not whitespace or comments.
func codeChildren(t *Tree, id NodeID) []NodeID {
	var out []NodeID
	for c := range children(t, id) {
		if !t.Kind(c).IsTrivia() {
			out = append(out, c)
		}
	}
	return out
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

// child is the first child of kind.
func child(t *Tree, id NodeID, kind Kind) NodeID {
	for c, e := id+1, t.SubtreeEnd(id); c < e; c = t.SubtreeEnd(c) {
		if t.Kind(c) == kind {
			return c
		}
	}
	return none
}

// childOfKinds is the first child of one of kinds.
func childOfKinds(t *Tree, id NodeID, kinds ...Kind) NodeID {
	for c := range children(t, id) {
		for _, k := range kinds {
			if t.Kind(c) == k {
				return c
			}
		}
	}
	return none
}

// parent is the parent (none for the root). Careful: the parent of a top-level node is the
// root, which is none too; code that asks whether a node's parent is the file uses
// t.ParentOK or isTopLevel.
func parent(t *Tree, id NodeID) NodeID {
	if p, ok := t.ParentOK(id); ok {
		return p
	}
	return none
}

func nextSibling(t *Tree, id NodeID) NodeID {
	if n, ok := t.NextSibling(id); ok {
		return n
	}
	return none
}

func prevSibling(t *Tree, id NodeID) NodeID {
	if n, ok := t.PrevSibling(id); ok {
		return n
	}
	return none
}

func nextCodeSibling(t *Tree, id NodeID) NodeID {
	if n, ok := t.NextCodeSibling(id); ok {
		return n
	}
	return none
}

func prevCodeSibling(t *Tree, id NodeID) NodeID {
	if n, ok := t.PrevCodeSibling(id); ok {
		return n
	}
	return none
}

func firstChild(t *Tree, id NodeID) NodeID {
	if n, ok := t.FirstChild(id); ok {
		return n
	}
	return none
}

// ancestors are the proper ancestors of id, innermost first (the root included).
func ancestors(t *Tree, id NodeID) iter.Seq[NodeID] {
	return func(yield func(NodeID) bool) {
		for a, ok := t.ParentOK(id); ok; a, ok = t.ParentOK(a) {
			if !yield(a) {
				return
			}
		}
	}
}

// strictParentOfKinds is getStrictParentOfType for any of kinds.
func strictParentOfKinds(t *Tree, id NodeID, kinds ...Kind) NodeID {
	for a := range ancestors(t, id) {
		for _, k := range kinds {
			if t.Kind(a) == k {
				return a
			}
		}
	}
	return none
}

// parentOrSelfOfKinds is getNonStrictParentOfType for any of kinds.
func parentOrSelfOfKinds(t *Tree, id NodeID, kinds ...Kind) NodeID {
	for _, k := range kinds {
		if t.Kind(id) == k {
			return id
		}
	}
	return strictParentOfKinds(t, id, kinds...)
}

// descendantsOfKind are the descendants of id (excluding id) of kind, in preorder.
func descendantsOfKind(t *Tree, id NodeID, kind Kind) iter.Seq[NodeID] {
	return func(yield func(NodeID) bool) {
		for d, e := id+1, t.SubtreeEnd(id); d < e; d++ {
			if t.Kind(d) == kind && !yield(d) {
				return
			}
		}
	}
}

var stringEntryKinds = NewKindSet(LITERAL_STRING_TEMPLATE_ENTRY, SHORT_STRING_TEMPLATE_ENTRY, LONG_STRING_TEMPLATE_ENTRY, ESCAPE_STRING_TEMPLATE_ENTRY)

// isPartOfString is isPartOf<KtStringTemplateEntry>().
func isPartOfString(t *Tree, id NodeID) bool {
	for n, ok := id, true; ok; n, ok = t.ParentOK(n) {
		if stringEntryKinds.Contains(t.Kind(n)) {
			return true
		}
	}
	return false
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

var namedDeclarationKinds = NewKindSet(CLASS, OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, ENUM_ENTRY,
	VALUE_PARAMETER, TYPE_PARAMETER, DESTRUCTURING_DECLARATION_ENTRY, SECONDARY_CONSTRUCTOR, PRIMARY_CONSTRUCTOR)

// isNamedDeclaration: KtNamedDeclaration kinds.
func isNamedDeclaration(k Kind) bool { return namedDeclarationKinds.Contains(k) }

// unquote strips backticks like KtPsiUtil.unquoteIdentifier.
func unquote(s string) string {
	if len(s) >= 2 && s[0] == '`' && s[len(s)-1] == '`' {
		return s[1 : len(s)-1]
	}
	return s
}

func firstExpressionChild(t *Tree, id NodeID) NodeID {
	for c, e := id+1, t.SubtreeEnd(id); c < e; c = t.SubtreeEnd(c) {
		if isExpression(t.Kind(c)) {
			return c
		}
	}
	return none
}

func lastExpressionChild(t *Tree, id NodeID) NodeID {
	last := none
	for c := range children(t, id) {
		if isExpression(t.Kind(c)) {
			last = c
		}
	}
	return last
}

func expressionChildren(t *Tree, id NodeID) []NodeID {
	var out []NodeID
	for c := range children(t, id) {
		if isExpression(t.Kind(c)) {
			out = append(out, c)
		}
	}
	return out
}

// nextExpressionSibling is the first expression after id among its siblings.
func nextExpressionSibling(t *Tree, id NodeID) NodeID {
	for c := nextSibling(t, id); c != none; c = nextSibling(t, c) {
		if isExpression(t.Kind(c)) {
			return c
		}
	}
	return none
}

// ------------------------------------------------------------------ modifiers & annotations

func modifierList(t *Tree, id NodeID) NodeID { return child(t, id, MODIFIER_LIST) }

// modifier is the modifier keyword token of kind.
func modifier(t *Tree, id NodeID, kind Kind) NodeID {
	if ml := modifierList(t, id); ml != none {
		return child(t, ml, kind)
	}
	return none
}

func hasModifier(t *Tree, id NodeID, kind Kind) bool { return modifier(t, id, kind) != none }
func isPrivate(t *Tree, id NodeID) bool              { return hasModifier(t, id, PRIVATE_KEYWORD) }
func isProtected(t *Tree, id NodeID) bool            { return hasModifier(t, id, PROTECTED_KEYWORD) }
func isInternal(t *Tree, id NodeID) bool             { return hasModifier(t, id, INTERNAL_KEYWORD) }
func isOverride(t *Tree, id NodeID) bool             { return hasModifier(t, id, OVERRIDE_KEYWORD) }
func isAbstract(t *Tree, id NodeID) bool             { return hasModifier(t, id, ABSTRACT_KEYWORD) }
func isOpen(t *Tree, id NodeID) bool                 { return hasModifier(t, id, OPEN_KEYWORD) }

// isPublic is psiUtil isPublic: no private, protected or internal modifier.
func isPublic(t *Tree, id NodeID) bool {
	return !isPrivate(t, id) && !isProtected(t, id) && !isInternal(t, id)
}

// isPublicNotOverridden is detekt's isPublicNotOverridden(considerProtectedAsPublic).
func isPublicNotOverridden(t *Tree, id NodeID, considerProtectedAsPublic bool) bool {
	public := isPublic(t, id) || (considerProtectedAsPublic && isProtected(t, id))
	return public && !isOverride(t, id)
}

// annotationEntries is KtAnnotated.annotationEntries (with `@[A B]` groups); for an annotated
// expression the entries directly on it.
func annotationEntries(t *Tree, id NodeID) []NodeID {
	holder := id
	if t.Kind(id) != ANNOTATED_EXPRESSION {
		holder = modifierList(t, id)
	}
	var out []NodeID
	if holder == none {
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

// annotationTypeReference is KtAnnotationEntry.typeReference.
func annotationTypeReference(t *Tree, entry NodeID) NodeID {
	if c := child(t, entry, CONSTRUCTOR_CALLEE); c != none {
		return child(t, c, TYPE_REFERENCE)
	}
	return none
}

// annotationShortName is KtAnnotationEntry.shortName.
func annotationShortName(t *Tree, entry NodeID) (string, bool) {
	tr := annotationTypeReference(t, entry)
	if tr == none {
		return "", false
	}
	ut := child(t, tr, USER_TYPE)
	if ut == none {
		return "", false
	}
	return userTypeReferencedName(t, ut)
}

// hasAnnotation is detekt's KtAnnotated.hasAnnotation(names...).
func hasAnnotation(t *Tree, id NodeID, names ...string) bool {
	for _, e := range annotationEntries(t, id) {
		if n, ok := annotationShortName(t, e); ok {
			for _, x := range names {
				if n == x {
					return true
				}
			}
		}
	}
	return false
}

// ------------------------------------------------------------------ types

// userTypeReferencedName is KtUserType.referencedName (last segment, unquoted).
func userTypeReferencedName(t *Tree, userType NodeID) (string, bool) {
	r := child(t, userType, REFERENCE_EXPRESSION)
	if r == none {
		return "", false
	}
	i := child(t, r, IDENTIFIER)
	if i == none {
		return "", false
	}
	return unquote(t.Str(i)), true
}

// typeElement is KtTypeReference.typeElement.
func typeElement(t *Tree, typeRef NodeID) NodeID {
	return childOfKinds(t, typeRef, USER_TYPE, NULLABLE_TYPE, FUNCTION_TYPE, DYNAMIC_TYPE, INTERSECTION_TYPE, UNION_TYPE)
}

// ------------------------------------------------------------------ declarations

func nameIdentifier(t *Tree, id NodeID) NodeID { return child(t, id, IDENTIFIER) }

// name is KtNamedDeclaration.name (unquoted).
func name(t *Tree, id NodeID) (string, bool) {
	i := nameIdentifier(t, id)
	if i == none {
		return "", false
	}
	return unquote(t.Str(i)), true
}

// nameOf is name or "" (Rust `name(..) == Some(x)` comparisons with a non-empty x).
func nameOf(t *Tree, id NodeID) string {
	n, _ := name(t, id)
	return n
}

// nameOrSelf is the element Entity.atName reports: the name identifier or the element.
func nameOrSelf(t *Tree, id NodeID) NodeID {
	if i := nameIdentifier(t, id); i != none {
		return i
	}
	return id
}

func valueParameterList(t *Tree, id NodeID) NodeID {
	switch t.Kind(id) {
	case CLASS:
		if pc := child(t, id, PRIMARY_CONSTRUCTOR); pc != none {
			return child(t, pc, VALUE_PARAMETER_LIST)
		}
		return none
	case LAMBDA_EXPRESSION:
		if fl := child(t, id, FUNCTION_LITERAL); fl != none {
			return child(t, fl, VALUE_PARAMETER_LIST)
		}
		return none
	}
	return child(t, id, VALUE_PARAMETER_LIST)
}

// valueParameters of a function, constructor, accessor, lambda, catch clause or class.
func valueParameters(t *Tree, id NodeID) []NodeID {
	if l := valueParameterList(t, id); l != none {
		return childrenOfKind(t, l, VALUE_PARAMETER)
	}
	return nil
}

// receiverTypeReference is the TYPE_REFERENCE followed by `.` of a function or property.
func receiverTypeReference(t *Tree, id NodeID) NodeID {
	for c := range children(t, id) {
		if t.Kind(c) == TYPE_REFERENCE {
			if n := nextCodeSibling(t, c); n != none && t.Kind(n) == DOT {
				return c
			}
		}
	}
	return none
}

// typeReference is the declared type: the TYPE_REFERENCE after a `:`.
func typeReference(t *Tree, id NodeID) NodeID {
	for c := range children(t, id) {
		if t.Kind(c) == TYPE_REFERENCE {
			if p := prevCodeSibling(t, c); p != none && t.Kind(p) == COLON {
				return c
			}
		}
	}
	return none
}

func equalsToken(t *Tree, id NodeID) NodeID { return child(t, id, EQ) }

// bodyExpression of a function, accessor, secondary constructor, initializer or literal.
func bodyExpression(t *Tree, id NodeID) NodeID {
	switch t.Kind(id) {
	case FUNCTION_LITERAL, CLASS_INITIALIZER, SECONDARY_CONSTRUCTOR:
		return child(t, id, BLOCK)
	case LAMBDA_EXPRESSION:
		if f := child(t, id, FUNCTION_LITERAL); f != none {
			return child(t, f, BLOCK)
		}
		return none
	}
	if eq := equalsToken(t, id); eq != none {
		return nextExpressionSibling(t, eq)
	}
	return child(t, id, BLOCK)
}

// bodyBlockExpression is bodyBlockExpression.
func bodyBlockExpression(t *Tree, id NodeID) NodeID {
	if b := bodyExpression(t, id); b != none && t.Kind(b) == BLOCK && equalsToken(t, id) == none {
		return b
	}
	return none
}

func hasBlockBody(t *Tree, id NodeID) bool { return equalsToken(t, id) == none }

// initializer is KtProperty.initializer (the expression after `=`).
func initializer(t *Tree, property NodeID) NodeID {
	if eq := equalsToken(t, property); eq != none {
		return nextExpressionSibling(t, eq)
	}
	return none
}

func propertyDelegate(t *Tree, property NodeID) NodeID { return child(t, property, PROPERTY_DELEGATE) }

func propertyDelegateExpression(t *Tree, property NodeID) NodeID {
	if d := propertyDelegate(t, property); d != none {
		return firstExpressionChild(t, d)
	}
	return none
}

func isVar(t *Tree, id NodeID) bool { return child(t, id, VAR_KEYWORD) != none }
func hasValOrVar(t *Tree, id NodeID) bool {
	return childOfKinds(t, id, VAL_KEYWORD, VAR_KEYWORD) != none
}

// propertyAccessor is KtProperty.getter or setter.
func propertyAccessor(t *Tree, property NodeID, getter bool) NodeID {
	kw := SET_KEYWORD
	if getter {
		kw = GET_KEYWORD
	}
	for _, a := range childrenOfKind(t, property, PROPERTY_ACCESSOR) {
		if child(t, a, kw) != none {
			return a
		}
	}
	return none
}

func isTopLevel(t *Tree, id NodeID) bool {
	p, ok := t.ParentOK(id)
	return ok && t.Kind(p) == KT_FILE
}

func isMember(t *Tree, id NodeID) bool {
	p, ok := t.ParentOK(id)
	return ok && t.Kind(p) == CLASS_BODY
}

func isLocal(t *Tree, id NodeID) bool { return !isTopLevel(t, id) && !isMember(t, id) }

// containingClassOrObject of a member, primary constructor (parameter) or initializer.
func containingClassOrObject(t *Tree, id NodeID) NodeID {
	p := parent(t, id)
	if p == none {
		return none
	}
	switch t.Kind(p) {
	case CLASS_BODY:
		if c := parent(t, p); c != none {
			switch t.Kind(c) {
			case CLASS, OBJECT_DECLARATION, ENUM_ENTRY:
				return c
			}
		}
	case VALUE_PARAMETER_LIST:
		if pc := parent(t, p); pc != none && t.Kind(pc) == PRIMARY_CONSTRUCTOR {
			return parent(t, pc)
		}
	case CLASS:
		if t.Kind(id) == PRIMARY_CONSTRUCTOR {
			return p
		}
	}
	return none
}

func isPrimaryConstructorParameter(t *Tree, param NodeID) bool {
	l := parent(t, param)
	if l == none {
		return false
	}
	o := parent(t, l)
	return o != none && t.Kind(o) == PRIMARY_CONSTRUCTOR
}

func isVararg(t *Tree, param NodeID) bool          { return hasModifier(t, param, VARARG_KEYWORD) }
func defaultValue(t *Tree, param NodeID) NodeID    { return initializer(t, param) }
func isInterface(t *Tree, class NodeID) bool       { return child(t, class, INTERFACE_KEYWORD) != none }
func isData(t *Tree, class NodeID) bool            { return hasModifier(t, class, DATA_KEYWORD) }
func isEnum(t *Tree, class NodeID) bool            { return hasModifier(t, class, ENUM_KEYWORD) }
func isSealed(t *Tree, class NodeID) bool          { return hasModifier(t, class, SEALED_KEYWORD) }
func isInner(t *Tree, class NodeID) bool           { return hasModifier(t, class, INNER_KEYWORD) }
func isAnnotationClass(t *Tree, class NodeID) bool { return hasModifier(t, class, ANNOTATION_KEYWORD) }

func isCompanion(t *Tree, object NodeID) bool {
	return t.Kind(object) == OBJECT_DECLARATION && hasModifier(t, object, COMPANION_KEYWORD)
}

func isObjectLiteral(t *Tree, object NodeID) bool {
	p := parent(t, object)
	return t.Kind(object) == OBJECT_DECLARATION && p != none && t.Kind(p) == OBJECT_LITERAL
}

func classBody(t *Tree, id NodeID) NodeID { return child(t, id, CLASS_BODY) }

// bodyDeclarations are the declarations of a class body (enum entries included).
func bodyDeclarations(t *Tree, id NodeID) []NodeID {
	var out []NodeID
	if b := classBody(t, id); b != none {
		for c := range children(t, b) {
			if isDeclaration(t.Kind(c)) {
				out = append(out, c)
			}
		}
	}
	return out
}

func primaryConstructor(t *Tree, class NodeID) NodeID { return child(t, class, PRIMARY_CONSTRUCTOR) }

func secondaryConstructors(t *Tree, class NodeID) []NodeID {
	if b := classBody(t, class); b != none {
		return childrenOfKind(t, b, SECONDARY_CONSTRUCTOR)
	}
	return nil
}

func companionObjects(t *Tree, class NodeID) []NodeID {
	var out []NodeID
	if b := classBody(t, class); b != none {
		for _, o := range childrenOfKind(t, b, OBJECT_DECLARATION) {
			if isCompanion(t, o) {
				out = append(out, o)
			}
		}
	}
	return out
}

func superTypeListEntries(t *Tree, id NodeID) []NodeID {
	var out []NodeID
	if l := child(t, id, SUPER_TYPE_LIST); l != none {
		for c := range children(t, l) {
			switch t.Kind(c) {
			case SUPER_TYPE_ENTRY, SUPER_TYPE_CALL_ENTRY, DELEGATED_SUPER_TYPE_ENTRY:
				out = append(out, c)
			}
		}
	}
	return out
}

func superTypeEntryTypeReference(t *Tree, entry NodeID) NodeID {
	if t.Kind(entry) == SUPER_TYPE_CALL_ENTRY {
		if c := child(t, entry, CONSTRUCTOR_CALLEE); c != none {
			return child(t, c, TYPE_REFERENCE)
		}
		return none
	}
	return child(t, entry, TYPE_REFERENCE)
}

// ------------------------------------------------------------------ expressions

// deparenthesize is KtPsiUtil.deparenthesize: strips parentheses, annotations and labels.
func deparenthesize(t *Tree, expr NodeID) NodeID {
	for {
		switch t.Kind(expr) {
		case PARENTHESIZED, ANNOTATED_EXPRESSION, LABELED_EXPRESSION:
			inner := lastExpressionChild(t, expr)
			if inner == none {
				return expr
			}
			expr = inner
		default:
			return expr
		}
	}
}

func calleeExpression(t *Tree, call NodeID) NodeID { return firstExpressionChild(t, call) }

// calleeExpressionIfAny is psiUtil getCalleeExpressionIfAny().
func calleeExpressionIfAny(t *Tree, expr NodeID) NodeID {
	element := expr
	if k := t.Kind(expr); k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION {
		if element = selectorExpression(t, expr); element == none {
			return none
		}
	}
	switch t.Kind(element) {
	case REFERENCE_EXPRESSION, OPERATION_REFERENCE:
		return element
	case CALL_EXPRESSION, ANNOTATION_ENTRY, SUPER_TYPE_CALL_ENTRY, CONSTRUCTOR_DELEGATION_CALL:
		return calleeExpression(t, element)
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		return calleeExpressionIfAny(t, element)
	case BINARY_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, BINARY_WITH_TYPE, IS_EXPRESSION:
		return operationReference(t, element)
	}
	return none
}

func valueArgumentList(t *Tree, call NodeID) NodeID { return child(t, call, VALUE_ARGUMENT_LIST) }
func lambdaArguments(t *Tree, call NodeID) []NodeID { return childrenOfKind(t, call, LAMBDA_ARGUMENT) }

// valueArguments are the arguments in parentheses followed by the lambda arguments.
func valueArguments(t *Tree, call NodeID) []NodeID {
	var out []NodeID
	if l := valueArgumentList(t, call); l != none {
		out = childrenOfKind(t, l, VALUE_ARGUMENT)
	}
	return append(out, lambdaArguments(t, call)...)
}

func argumentExpression(t *Tree, arg NodeID) NodeID { return firstExpressionChild(t, arg) }

// argumentName is KtValueArgument.getArgumentName()?.asName.
func argumentName(t *Tree, arg NodeID) (string, bool) {
	n := child(t, arg, VALUE_ARGUMENT_NAME)
	if n == none {
		return "", false
	}
	return unquote(strings.TrimSpace(t.Str(n))), true
}

// callName is the callee's name of a simple call `foo(...)` ("": not a simple call).
func callName(t *Tree, call NodeID) string {
	c := calleeExpression(t, call)
	if c == none || t.Kind(c) != REFERENCE_EXPRESSION {
		return ""
	}
	return unquote(t.Str(c))
}

func receiverExpression(t *Tree, q NodeID) NodeID { return firstExpressionChild(t, q) }

func selectorExpression(t *Tree, q NodeID) NodeID {
	op := childOfKinds(t, q, DOT, SAFE_ACCESS)
	if op == none {
		return none
	}
	return nextExpressionSibling(t, op)
}

func operationReference(t *Tree, id NodeID) NodeID { return child(t, id, OPERATION_REFERENCE) }

// operationToken is the kind of the operation token (IDENTIFIER for infix calls; 0: none).
func operationToken(t *Tree, id NodeID) Kind {
	op := operationReference(t, id)
	if op == none {
		return 0
	}
	if c := firstChild(t, op); c != none {
		return t.Kind(c)
	}
	return 0
}

func binaryLeft(t *Tree, bin NodeID) NodeID {
	op := operationReference(t, bin)
	if op == none {
		return none
	}
	last := none
	for c := range children(t, bin) {
		if c == op {
			break
		}
		if isExpression(t.Kind(c)) {
			last = c
		}
	}
	return last
}

func binaryRight(t *Tree, bin NodeID) NodeID {
	op := operationReference(t, bin)
	if op == none {
		return none
	}
	return nextExpressionSibling(t, op)
}

// unaryBase is KtUnaryExpression.baseExpression.
func unaryBase(t *Tree, id NodeID) NodeID {
	for c := range children(t, id) {
		if k := t.Kind(c); k != OPERATION_REFERENCE && isExpression(k) {
			return c
		}
	}
	return none
}

// isNullCheck is detekt's isNullCheck (eq) / isNonNullCheck.
func isNullCheck(t *Tree, bin NodeID, eq bool) bool {
	tok := EXCLEQ
	if eq {
		tok = EQEQ
	}
	if operationToken(t, bin) != tok {
		return false
	}
	l, r := binaryLeft(t, bin), binaryRight(t, bin)
	return (l != none && t.Str(l) == "null") || (r != none && t.Str(r) == "null")
}

// childExpression is the first expression child of id's child of kind (THEN, ELSE, BODY, ...).
func childExpression(t *Tree, id NodeID, kind Kind) NodeID {
	if c := child(t, id, kind); c != none {
		return firstExpressionChild(t, c)
	}
	return none
}

func ifCondition(t *Tree, n NodeID) NodeID { return childExpression(t, n, CONDITION) }
func ifThen(t *Tree, n NodeID) NodeID      { return childExpression(t, n, THEN) }
func ifElse(t *Tree, n NodeID) NodeID      { return childExpression(t, n, ELSE) }
func loopBody(t *Tree, n NodeID) NodeID    { return childExpression(t, n, BODY) }

func blockStatements(t *Tree, block NodeID) []NodeID { return expressionChildren(t, block) }

func functionLiteral(t *Tree, lambda NodeID) NodeID { return child(t, lambda, FUNCTION_LITERAL) }

// lambdaArgumentExpression is KtLambdaArgument.getLambdaExpression().
func lambdaArgumentExpression(t *Tree, arg NodeID) NodeID {
	e := firstExpressionChild(t, arg)
	if e == none {
		return none
	}
	if d := deparenthesize(t, e); t.Kind(d) == LAMBDA_EXPRESSION {
		return d
	}
	return none
}

func returnedExpression(t *Tree, ret NodeID) NodeID { return firstExpressionChild(t, ret) }

// targetLabel is the label of a return, break or continue (without `@`).
func targetLabel(t *Tree, jump NodeID) (string, bool) {
	lq := child(t, jump, LABEL_QUALIFIER)
	if lq == none {
		return "", false
	}
	l := child(t, lq, LABEL)
	if l == none {
		return "", false
	}
	i := child(t, l, IDENTIFIER)
	if i == none {
		return "", false
	}
	return unquote(t.Str(i)), true
}

func stringEntries(t *Tree, template NodeID) []NodeID {
	var out []NodeID
	for c := range children(t, template) {
		if stringEntryKinds.Contains(t.Kind(c)) {
			out = append(out, c)
		}
	}
	return out
}

func isRawString(t *Tree, template NodeID) bool {
	q := child(t, template, OPEN_QUOTE)
	return q != none && strings.HasSuffix(t.Str(q), `"""`)
}

func hasInterpolation(t *Tree, template NodeID) bool {
	for c := range children(t, template) {
		if k := t.Kind(c); k == SHORT_STRING_TEMPLATE_ENTRY || k == LONG_STRING_TEMPLATE_ENTRY {
			return true
		}
	}
	return false
}

// ------------------------------------------------------------------ file

// packageName is KtFile.packageFqName as text ("" for the root package).
func packageName(t *Tree) string {
	pd := child(t, RootNode, PACKAGE_DIRECTIVE)
	if pd == none {
		return ""
	}
	e := childOfKinds(t, pd, DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION)
	if e == none {
		return ""
	}
	parts := strings.Split(t.Str(e), ".")
	for i, p := range parts {
		parts[i] = unquote(strings.TrimSpace(p))
	}
	return strings.Join(parts, ".")
}

// ------------------------------------------------------------------ detekt MethodSignature.kt

func isEqualsFunction(t *Tree, f NodeID) bool {
	return nameOf(t, f) == "equals" && isOverride(t, f) && hasCorrectEqualsParameter(t, f) && receiverTypeReference(t, f) == none
}

func hasCorrectEqualsParameter(t *Tree, f NodeID) bool {
	ps := valueParameters(t, f)
	if len(ps) != 1 {
		return false
	}
	tr := typeReference(t, ps[0])
	return tr != none && (t.Str(tr) == "Any?" || t.Str(tr) == "kotlin.Any?")
}

func isHashCodeFunction(t *Tree, f NodeID) bool {
	return nameOf(t, f) == "hashCode" && isOverride(t, f) && len(valueParameters(t, f)) == 0 && receiverTypeReference(t, f) == none
}

func isJvmFinalizeFunction(t *Tree, f NodeID) bool {
	return nameOf(t, f) == "finalize" && len(valueParameters(t, f)) == 0 && !isOverride(t, f) && !isPrivate(t, f)
}

func isMainFunction(t *Tree, f NodeID) bool {
	if nameOf(t, f) != "main" || !isPublicNotOverridden(t, f, false) {
		return false
	}
	ps := valueParameters(t, f)
	trText := func(p NodeID) string {
		if tr := typeReference(t, p); tr != none {
			return t.Str(tr)
		}
		return "\x00"
	}
	hasMainParam := len(ps) == 0 || (len(ps) == 1 && trText(ps[0]) == "Array<String>") ||
		(len(ps) == 1 && isVararg(t, ps[0]) && trText(ps[0]) == "String")
	if !hasMainParam {
		return false
	}
	inObject := false
	if p := parent(t, f); p != none {
		if o := parent(t, p); o != none && t.Kind(o) == OBJECT_DECLARATION {
			inObject = hasAnnotation(t, f, "JvmStatic", "kotlin.jvm.JvmStatic")
		}
	}
	return isTopLevel(t, f) || inObject
}
