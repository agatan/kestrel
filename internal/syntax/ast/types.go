package ast

// Hand-written accessors of crates/kestrel_syntax/src/ast/types.rs (the rest is generated).

import "github.com/agatan/kestrel/internal/syntax"

// KtTypeElement is KtUserType, KtNullableType, KtFunctionType, KtDynamicType,
// KtIntersectionType or KtUnionType; the node kind tells which (User, Nullable, ... below).
type KtTypeElement syntax.NodeID

func AsKtTypeElement(t *syntax.Tree, n syntax.NodeID) (KtTypeElement, bool) {
	return KtTypeElement(n), IsTypeElementKind(t.Kind(n))
}

func (x KtTypeElement) Node() syntax.NodeID { return syntax.NodeID(x) }

func (x KtTypeElement) User(t *syntax.Tree) (KtUserType, bool) {
	return AsKtUserType(t, syntax.NodeID(x))
}
func (x KtTypeElement) Nullable(t *syntax.Tree) (KtNullableType, bool) {
	return AsKtNullableType(t, syntax.NodeID(x))
}
func (x KtTypeElement) Function(t *syntax.Tree) (KtFunctionType, bool) {
	return AsKtFunctionType(t, syntax.NodeID(x))
}

func (x KtTypeElement) TypeArgumentsAsTypes(t *syntax.Tree) []KtTypeReference {
	var out []KtTypeReference
	switch t.Kind(syntax.NodeID(x)) {
	case syntax.USER_TYPE:
		s := KtUserType(x).TypeArguments(t)
		for p, ok := s.Next(); ok; p, ok = s.Next() {
			if r, ok := p.TypeReference(t); ok {
				out = append(out, r)
			}
		}
	case syntax.NULLABLE_TYPE:
		if i, ok := KtNullableType(x).InnerType(t); ok {
			return i.TypeArgumentsAsTypes(t)
		}
	case syntax.FUNCTION_TYPE:
		f := KtFunctionType(x)
		if r, ok := f.ReceiverTypeReference(t); ok {
			out = append(out, r)
		}
		s := f.Parameters(t)
		for p, ok := s.Next(); ok; p, ok = s.Next() {
			if r, ok := p.TypeReference(t); ok {
				out = append(out, r)
			}
		}
		if r, ok := f.ReturnTypeReference(t); ok {
			out = append(out, r)
		}
	}
	return out
}

func (x KtTypeReference) userType(t *syntax.Tree) (KtUserType, bool) {
	e, ok := x.TypeElement(t)
	if !ok {
		return 0, false
	}
	return e.User(t)
}

func (x KtTypeReference) IsPlaceholder(t *syntax.Tree) bool {
	u, ok := x.userType(t)
	if !ok {
		return false
	}
	r, ok := u.ReferenceExpression(t)
	if !ok {
		return false
	}
	i, ok := r.Identifier(t)
	return ok && t.Str(i) == "_"
}

func (x KtTypeReference) NameForReceiverLabel(t *syntax.Tree) (string, bool) {
	u, ok := x.userType(t)
	if !ok {
		return "", false
	}
	return u.ReferencedName(t)
}

func (x KtFunctionType) Parameters(t *syntax.Tree) Seq[KtParameter] {
	l, ok := x.ParameterList(t)
	if !ok {
		return Seq[KtParameter]{}
	}
	return l.Parameters(t)
}

func (x KtIntersectionType) LeftTypeRef(t *syntax.Tree) (KtTypeReference, bool) {
	return childrenOf[KtTypeReference](t, syntax.NodeID(x), syntax.TYPE_REFERENCE).First()
}

func (x KtIntersectionType) RightTypeRef(t *syntax.Tree) (KtTypeReference, bool) {
	return childrenOf[KtTypeReference](t, syntax.NodeID(x), syntax.TYPE_REFERENCE).Nth(1)
}

// KtProjectionKind is KtProjectionKind.
type KtProjectionKind uint8

const (
	ProjectionIn KtProjectionKind = iota
	ProjectionOut
	ProjectionStar
	ProjectionNone
)

// String is the Rust variant name.
func (p KtProjectionKind) String() string { return [...]string{"In", "Out", "Star", "None"}[p] }

func (x KtTypeProjection) ProjectionKind(t *syntax.Tree) KtProjectionKind {
	if hasChild(t, syntax.NodeID(x), syntax.MUL) {
		return ProjectionStar
	}
	m, ok := x.ModifierList(t)
	switch {
	case ok && m.HasModifier(t, syntax.IN_KEYWORD):
		return ProjectionIn
	case ok && m.HasModifier(t, syntax.OUT_KEYWORD):
		return ProjectionOut
	}
	return ProjectionNone
}

func canCastKtTypeElement(k syntax.Kind) bool { return IsTypeElementKind(k) }
