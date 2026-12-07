package inference

// Port of PostponedResolvedAtomMarker.kt and the postponed-atom part of
// ConstraintSystemUtilContext.kt via crates/kestrel_resolve/src/inference/postponed.rs. Body
// resolution implements these interfaces for its FIR-like atoms (ConeResolvedLambdaAtom,
// ConeLambdaWithTypeVariableAsExpectedTypeAtom, ConeResolvedCallableReferenceAtom, collection
// literals, context-sensitive names); atoms are shared pointers mutated through any reference,
// and identity is interface equality.

import "github.com/agatan/kestrel/internal/sema"

// AtomKind is the sealed ConePostponedResolvedAtom hierarchy.
type AtomKind uint8

const (
	// AtomResolvedLambda is ConeResolvedLambdaAtom (a ConeLambdaAtom, function-like, not
	// revisable).
	AtomResolvedLambda AtomKind = iota
	// AtomLambdaWithTypeVariableAsExpectedType is ConeLambdaWithTypeVariableAsExpectedTypeAtom
	// (a ConeLambdaAtom, revisable).
	AtomLambdaWithTypeVariableAsExpectedType
	// AtomResolvedCallableReference is ConeResolvedCallableReferenceAtom (revisable).
	AtomResolvedCallableReference
	// AtomCollectionLiteral is ConeCollectionLiteralAtom (expected type as static receiver).
	AtomCollectionLiteral
	// AtomSimpleNameForContextSensitiveResolution (expected type as static receiver).
	AtomSimpleNameForContextSensitiveResolution
	// AtomContextSensitiveAlternativeForQualifier (IDE mode only).
	AtomContextSensitiveAlternativeForQualifier
)

// IsLambdaAtom: this is ConeLambdaAtom.
func (k AtomKind) IsLambdaAtom() bool {
	return k == AtomResolvedLambda || k == AtomLambdaWithTypeVariableAsExpectedType
}

// PostponedAtom is PostponedResolvedAtomMarker.
type PostponedAtom interface {
	// ExpectedType (0: none).
	ExpectedType() sema.TypeId
	Analyzed() bool
	Kind() AtomKind
}

// isExpectedTypeAsStaticReceiver: this is ExpectedTypeAsStaticReceiverAtomMarker.
func isExpectedTypeAsStaticReceiver(a PostponedAtom) bool {
	k := a.Kind()
	return k == AtomCollectionLiteral || k == AtomSimpleNameForContextSensitiveResolution
}

// FunctionLikeAtom is FunctionLikeAtomMarker: a lambda or a callable reference.
type FunctionLikeAtom interface {
	PostponedAtom
	// InputTypes need to be proper to start the analysis of the atom (unless PCLA).
	InputTypes() []sema.TypeId
	// OutputType might be refined after the analysis (usually the return type; 0: none).
	OutputType() sema.TypeId
}

// RevisableAtom is PostponedAtomWithRevisableExpectedType (FIR's are all
// PostponedAtomWithRevisableExpectedTypeAndRegisteredTypeVariables), plus the atom part of
// ConstraintSystemUtilContext.
type RevisableAtom interface {
	FunctionLikeAtom
	// RevisedExpectedType (0: none).
	RevisedExpectedType() sema.TypeId
	ReviseExpectedType(t sema.TypeId)
	RegisteredTypeVariables() []sema.TypeVarId
	AddRegisteredTypeVariables(vs []sema.TypeVarId)
	// NeedsResolution: a PostponedCallableReferenceMarker's needsResolution (lambdas: false).
	NeedsResolution() bool
	// CreateArgumentConstraintPosition: ConeRegularLambdaArgumentConstraintPosition for a
	// return expression of an anonymous function, ConeArgumentConstraintPosition otherwise.
	CreateArgumentConstraintPosition() ConstraintPosition
	// IsFunctionExpression: an anonymous function that is not a lambda.
	IsFunctionExpression() bool
	IsFunctionExpressionWithReceiver() bool
	ContextParameterCountOfFunctionExpression() int
	IsLambda() bool
	IsSuspend() bool
}

// LambdaWithTypeVariableAsExpectedType is LambdaWithTypeVariableAsExpectedTypeMarker
// (parameter type lists: nil is null, 0 elements are null types).
type LambdaWithTypeVariableAsExpectedType interface {
	RevisableAtom
	ParameterTypesFromDeclaration() ([]sema.TypeId, bool)
	UpdateParameterTypesFromDeclaration(types []sema.TypeId, ok bool)
	// ExtractLambdaParameterTypesFromDeclaration is extractLambdaParameterTypesFromDeclaration:
	// for a lambda the declared value parameter types (false: no parameters); for a function
	// expression context parameter, receiver and value parameter types.
	ExtractLambdaParameterTypesFromDeclaration() ([]sema.TypeId, bool)
}
