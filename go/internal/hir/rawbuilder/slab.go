package rawbuilder

import "github.com/agatan/ktrs/go/internal/hir"

// slab hands out node payloads from chunks (4 elements, doubling up to 256): the payloads of
// a file are a few allocations instead of one each. Pointers stay valid: a full chunk is
// replaced, never grown.
type slab[T any] struct{ buf []T }

func alloc[T any](s *slab[T], v T) *T {
	if len(s.buf) == cap(s.buf) {
		s.buf = make([]T, 0, min(256, max(4, 2*cap(s.buf))))
	}
	s.buf = append(s.buf, v)
	return &s.buf[len(s.buf)-1]
}

// slabs are the payload slabs of one builder (one per payload kind built in methods).
type slabs struct {
	AccessorDecl                     slab[hir.AccessorDecl]
	AnnotationCall                   slab[hir.AnnotationCall]
	AnonymousFunctionDecl            slab[hir.AnonymousFunctionDecl]
	AnonymousFunctionExpr            slab[hir.AnonymousFunctionExpr]
	AnonymousInitializerDecl         slab[hir.AnonymousInitializerDecl]
	AnonymousObjectExpr              slab[hir.AnonymousObjectExpr]
	Assignment                       slab[hir.Assignment]
	AugmentedAssignment              slab[hir.AugmentedAssignment]
	BackingFieldDecl                 slab[hir.BackingFieldDecl]
	Block                            slab[hir.Block]
	BooleanOperator                  slab[hir.BooleanOperator]
	Break                            slab[hir.Break]
	Call                             slab[hir.Call]
	CallableReference                slab[hir.CallableReference]
	CheckNotNull                     slab[hir.CheckNotNull]
	CheckedSafeCallSubject           slab[hir.CheckedSafeCallSubject]
	ClassDecl                        slab[hir.ClassDecl]
	CollectionLiteral                slab[hir.CollectionLiteral]
	Comparison                       slab[hir.Comparison]
	ComponentCall                    slab[hir.ComponentCall]
	ConstructorDecl                  slab[hir.ConstructorDecl]
	Continue                         slab[hir.Continue]
	ContractDescription              slab[hir.ContractDescription]
	DanglingModifierListDecl         slab[hir.DanglingModifierListDecl]
	DelegatedConstructorCall         slab[hir.DelegatedConstructorCall]
	DoWhile                          slab[hir.DoWhile]
	DynamicTypeRef                   slab[hir.DynamicTypeRef]
	Elvis                            slab[hir.Elvis]
	EnumEntryDecl                    slab[hir.EnumEntryDecl]
	Equality                         slab[hir.Equality]
	ErrorExpr                        slab[hir.ErrorExpr]
	ErrorTypeRef                     slab[hir.ErrorTypeRef]
	FieldDecl                        slab[hir.FieldDecl]
	File                             slab[hir.File]
	FunctionDecl                     slab[hir.FunctionDecl]
	FunctionTypeRef                  slab[hir.FunctionTypeRef]
	GeneratedTypeRef                 slab[hir.GeneratedTypeRef]
	GetClass                         slab[hir.GetClass]
	ImplicitBuiltinTypeRef           slab[hir.ImplicitBuiltinTypeRef]
	IncrementDecrement               slab[hir.IncrementDecrement]
	IndexedAccessAugmentedAssignment slab[hir.IndexedAccessAugmentedAssignment]
	IntersectionTypeRef              slab[hir.IntersectionTypeRef]
	Label                            slab[hir.Label]
	Literal                          slab[hir.Literal]
	MultiDelegatedConstructorCall    slab[hir.MultiDelegatedConstructorCall]
	QualifiedAccess                  slab[hir.QualifiedAccess]
	QualifiedErrorAccess             slab[hir.QualifiedErrorAccess]
	ReceiverParameter                slab[hir.ReceiverParameter]
	Return                           slab[hir.Return]
	SafeCall                         slab[hir.SafeCall]
	StringConcatenation              slab[hir.StringConcatenation]
	Throw                            slab[hir.Throw]
	Try                              slab[hir.Try]
	TypeAliasDecl                    slab[hir.TypeAliasDecl]
	TypeOperatorCall                 slab[hir.TypeOperatorCall]
	TypeParameterDecl                slab[hir.TypeParameterDecl]
	TypeParameterTypeRef             slab[hir.TypeParameterTypeRef]
	UnionTypeRef                     slab[hir.UnionTypeRef]
	UserTypeRef                      slab[hir.UserTypeRef]
	ValueParameterDecl               slab[hir.ValueParameterDecl]
	When                             slab[hir.When]
	While                            slab[hir.While]
	WrappedDelegate                  slab[hir.WrappedDelegate]
}
