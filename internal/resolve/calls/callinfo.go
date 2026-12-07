package calls

// Port of CallInfo.kt and CallKind.kt via crates/kestrel_resolve/src/calls/call_info.rs.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// ImplicitInvokeMode is ImplicitInvokeMode.
type ImplicitInvokeMode uint8

const (
	InvokeNone ImplicitInvokeMode = iota
	InvokeRegular
	InvokeReceiverAsArgument
)

// CallSiteKind is the kind of the call site of a call (what stages check with `is`).
type CallSiteKind uint8

const (
	// SiteFunctionCall is FirFunctionCall (IsImplicitInvoke: FirImplicitInvokeCall;
	// IsCallWithExplicitReceiver of the implicit invoke call).
	SiteFunctionCall CallSiteKind = iota
	// SitePropertyAccess is FirPropertyAccessExpression (or another access in variable
	// position).
	SitePropertyAccess
	// SiteVariableAssignment is the lhs of FirVariableAssignment.
	SiteVariableAssignment
	SiteCallableReference
	SiteDelegatedConstructorCall
	SiteAnnotationCall
	// SiteSynthetic: synthetic calls (when, try, elvis, !!, ...).
	SiteSynthetic
)

// CallSite is the call site of a call (callSite: FirElement).
type CallSite struct {
	Kind                       CallSiteKind
	Expr                       ExprRef
	Origin                     hir.CallOrigin
	IsImplicitInvoke           bool
	IsCallWithExplicitReceiver bool
	// CalleeName is the name of the function call's callee (calleeReference.name), which the
	// candidates of an implicit invoke (`invoke`) share with their call site (0: unknown).
	CalleeName sema.Name
}

// FunctionCallOrigin is `callSite is FirFunctionCall && callSite.origin` (false: not a call).
func (s CallSite) FunctionCallOrigin() (hir.CallOrigin, bool) {
	return s.Origin, s.Kind == SiteFunctionCall
}

// CallArgument is an argument as written: the expression and its FirNamedArgumentExpression /
// FirSpreadArgumentExpression wrapper.
type CallArgument struct {
	Expr ExprRef
	Kind hir.ArgumentKind
	// Name of named arguments.
	ArgName sema.Name
	// Source of the wrapper (or of the expression for positional arguments).
	Source sema.Source
}

func PositionalArgument(e ExprRef, source sema.Source) CallArgument {
	return CallArgument{Expr: e, Kind: hir.ArgPositional, Source: source}
}

// Name is FirNamedArgumentExpression.name (0: none).
func (a *CallArgument) Name() sema.Name {
	if a.Kind == hir.ArgNamed || a.Kind == hir.ArgNamedSpread {
		return a.ArgName
	}
	return 0
}

// IsSpread is FirWrappedArgumentExpression.isSpread.
func (a *CallArgument) IsSpread() bool {
	return a.Kind == hir.ArgSpread || a.Kind == hir.ArgNamedSpread
}

// CallKind is CallKind (each with its resolutionSequence); CustomForIde is not used by the
// compiler and not ported.
type CallKind uint8

const (
	KindVariableAccess CallKind = iota
	KindSyntheticSelect
	KindFunction
	KindCollectionLiteral
	KindDelegatingConstructorCall
	KindCallableReference
	KindSyntheticIdForCallableReferencesResolution
)

var resolutionSequences = [...][]Stage{
	KindVariableAccess: {StageCheckHiddenDeclaration, StageCheckVisibility, StageDiscriminateSyntheticAndForbiddenProperties, StageNoTypeArguments,
		StageInitializeEmptyArgumentMap, StageCreateFreshTypeVariableSubstitutor, StageCollectTypeVariableUsagesInfo, StageCheckDispatchReceiver,
		StageCheckExtensionReceiver, StageCheckContextArguments, StageCheckShadowedImplicits, StageCheckLowPriorityInOverloadResolution,
		StageProcessDynamicExtensionAnnotation, StageLowerPriorityIfDynamic, StageConstraintSystemForks, StageCheckIncompatibleTypeVariableUpperBounds,
		StageTypeParameterAsCallable, StageTypeVariablesInExplicitReceivers},
	KindSyntheticSelect: {StageMapArguments, StageNoTypeArguments, StageCreateFreshTypeVariableSubstitutor, StageCollectTypeVariableUsagesInfo,
		StageCheckArguments, StageEagerResolveOfCallableReferences, StageConstraintSystemForks, StageCheckIncompatibleTypeVariableUpperBounds},
	KindFunction: {StageCheckHiddenDeclaration, StageCheckVisibility, StageDiscriminateSyntheticAndForbiddenProperties, StageMapArguments,
		StageMapTypeArguments, StageCreateFreshTypeVariableSubstitutor, StageCollectTypeVariableUsagesInfo, StageCheckDispatchReceiver,
		StageCheckExtensionReceiver, StageCheckArguments, StageCheckContextArguments, StageCheckShadowedImplicits, StageCheckCallModifiers,
		StageEagerResolveOfCallableReferences, StageEagerResolveOfCollectionLiteral, StageEagerResolveOfContextSensitiveSimpleName,
		StageCheckLowPriorityInOverloadResolution, StageProcessDynamicExtensionAnnotation, StageLowerPriorityIfDynamic, StageConstraintSystemForks,
		StageCheckIncompatibleTypeVariableUpperBounds, StageTypeParameterAsCallable, StageTypeVariablesInExplicitReceivers,
		StageInferThrowableTypeParameterToUpperBound, StageCheckLambdaAgainstTypeVariableContradiction},
	KindCollectionLiteral: {StageCheckHiddenDeclaration, StageMapArguments, StageMapTypeArguments, StageCreateFreshTypeVariableSubstitutor,
		StageCollectTypeVariableUsagesInfo, StageCheckCallModifiers, StageCheckLowPriorityInOverloadResolution},
	KindDelegatingConstructorCall: {StageCheckHiddenDeclaration, StageCheckVisibility, StageMapArguments, StageMapTypeArguments,
		StageCreateFreshTypeVariableSubstitutor, StageCollectTypeVariableUsagesInfo, StageCheckDispatchReceiver, StageCheckExtensionReceiver,
		StageCheckArguments, StageCheckContextArguments, StageCheckShadowedImplicits, StageEagerResolveOfCallableReferences,
		StageEagerResolveOfCollectionLiteral, StageEagerResolveOfContextSensitiveSimpleName, StageConstraintSystemForks,
		StageCheckIncompatibleTypeVariableUpperBounds, StageCheckLambdaAgainstTypeVariableContradiction},
	KindCallableReference: {StageCheckHiddenDeclaration, StageCheckVisibility, StageDiscriminateSyntheticAndForbiddenProperties, StageNoTypeArguments,
		StageInitializeEmptyArgumentMap, StageCreateFreshTypeVariableSubstitutor, StageCollectTypeVariableUsagesInfo, StageCheckDispatchReceiver,
		StageCheckExtensionReceiver, StageCheckContextArguments, StageCheckShadowedImplicits, StageCheckCallableReferenceExpectedType,
		StageCheckLowPriorityInOverloadResolution, StageCheckIncompatibleTypeVariableUpperBounds, StageProcessDynamicExtensionAnnotation,
		StageLowerPriorityIfDynamic, StageTypeVariablesInExplicitReceivers},
	KindSyntheticIdForCallableReferencesResolution: {StageMapArguments, StageMapTypeArguments, StageCreateFreshTypeVariableSubstitutor,
		StageCollectTypeVariableUsagesInfo, StageCheckArguments, StageEagerResolveOfCallableReferences, StageConstraintSystemForks,
		StageCheckIncompatibleTypeVariableUpperBounds},
}

var collectionLiteralWithAdditionalStages = []Stage{StageCheckHiddenDeclaration, StageMapArguments, StageMapTypeArguments,
	StageCreateFreshTypeVariableSubstitutor, StageCollectTypeVariableUsagesInfo, StageCheckCallModifiers, StageCheckLowPriorityInOverloadResolution,
	StageCheckVisibility, StageCheckArguments, StageCheckDispatchReceiver, StageCheckExtensionReceiver, StageCheckContextArguments,
	StageCheckShadowedImplicits, StageEagerResolveOfCollectionLiteral, StageEagerResolveOfContextSensitiveSimpleName,
	StageEagerResolveOfCallableReferences, StageCheckLambdaAgainstTypeVariableContradiction, StageInferThrowableTypeParameterToUpperBound,
	StageCheckIncompatibleTypeVariableUpperBounds}

// ResolutionSequence is resolutionSequence.
func (k CallKind) ResolutionSequence() []Stage { return resolutionSequences[k] }

// ResolutionSequenceWithAdditionalStages is resolutionSequenceWithAdditionalStages.
func (k CallKind) ResolutionSequenceWithAdditionalStages() []Stage {
	if k == KindCollectionLiteral {
		return collectionLiteralWithAdditionalStages
	}
	return k.ResolutionSequence()
}

// CallableReferenceLhsAsType is CallableReferenceLhsAsType (the LHS denotes a type).
type CallableReferenceLhsAsType struct{ Type sema.TypeId }

// CallableReferenceData is the additional data of a CallableReferenceInfo.
type CallableReferenceData struct {
	ExpectedType          sema.TypeId // 0: none
	LhsAsType             *CallableReferenceLhsAsType
	HasSyntheticOuterCall bool
}

// ExplicitReceiver is an explicit receiver of a call: an expression (qualifiers and `super`
// included) or a stub of a given type (buildExpressionStub for callable reference LHS types).
type ExplicitReceiver struct {
	IsStub bool
	Expr   ExprRef
	// Stub: coneTypeOrNull and source.
	StubType   sema.TypeId
	StubSource sema.Source
}

// TypeArgumentKind is the FirTypeProjection kind of an explicit type argument.
type TypeArgumentKind uint8

const (
	// TypeArgType is FirTypeProjectionWithVariance (variance is meaningless for call type
	// arguments and reported by checkers).
	TypeArgType TypeArgumentKind = iota
	// TypeArgPlaceholder is FirPlaceholderProjection (`_`).
	TypeArgPlaceholder
	// TypeArgStar is FirStarProjection.
	TypeArgStar
)

// TypeArgument is an explicit type argument.
type TypeArgument struct {
	Kind     TypeArgumentKind
	Type     sema.TypeId
	Variance sema.Variance
	Source   sema.Source
}

// CallInfo is CallInfo (and CallableReferenceInfo when CallableReference is set). Slices are
// never mutated after creation.
type CallInfo struct {
	CallSite CallSite
	CallKind CallKind
	Name     sema.Name
	// ExplicitReceiver (nil: none).
	ExplicitReceiver                        *ExplicitReceiver
	Arguments                               []CallArgument
	IsUsedAsGetClassReceiver                bool
	TypeArguments                           []TypeArgument
	CandidateForCommonInvokeReceiver        *Candidate
	ResolutionMode                          Mode
	Origin                                  hir.CallOrigin
	ImplicitInvokeMode                      ImplicitInvokeMode
	ContainingCandidateForCollectionLiteral *Candidate
	IsImplicitInvokeReceiver                bool
	// ArgumentAtoms are argumentAtoms.
	ArgumentAtoms     []*Atom
	CallableReference *CallableReferenceData
	// fastRejects, when set, enables the argument pre-check of ProcessCandidate
	// (certainArgumentMismatch) and records the candidates it rejected; derived infos share it.
	fastRejects *fastRejects
}

// CallInfoInit are the parameters of NewCallInfo.
type CallInfoInit struct {
	CallSite                 CallSite
	CallKind                 CallKind
	Name                     sema.Name
	ExplicitReceiver         *ExplicitReceiver
	Arguments                []CallArgument
	TypeArguments            []TypeArgument
	ResolutionMode           Mode
	Origin                   hir.CallOrigin
	ImplicitInvokeMode       ImplicitInvokeMode
	IsUsedAsGetClassReceiver bool
}

func NewCallInfo(h Host, in CallInfoInit) *CallInfo {
	atoms := make([]*Atom, len(in.Arguments))
	for i := range in.Arguments {
		atoms[i] = createRawAtom(h, &in.Arguments[i])
	}
	info := h.Arena().callInfo()
	*info = CallInfo{CallSite: in.CallSite, CallKind: in.CallKind, Name: in.Name, ExplicitReceiver: in.ExplicitReceiver, Arguments: in.Arguments,
		IsUsedAsGetClassReceiver: in.IsUsedAsGetClassReceiver, TypeArguments: in.TypeArguments, ResolutionMode: in.ResolutionMode, Origin: in.Origin,
		ImplicitInvokeMode: in.ImplicitInvokeMode, ArgumentAtoms: atoms}
	return info
}

// IsNonTrivialCollectionLiteralCall is isNonTrivialCollectionLiteralCall.
func (c *CallInfo) IsNonTrivialCollectionLiteralCall() bool {
	return c.ContainingCandidateForCollectionLiteral != nil
}

// IsImplicitInvoke is isImplicitInvoke.
func (c *CallInfo) IsImplicitInvoke() bool { return c.ImplicitInvokeMode != InvokeNone }

// AsImplicitInvokeReceiver is asImplicitInvokeReceiver().
func (c *CallInfo) AsImplicitInvokeReceiver() *CallInfo {
	r := *c
	r.CallKind, r.TypeArguments, r.Arguments, r.ArgumentAtoms, r.IsImplicitInvokeReceiver = KindVariableAccess, nil, nil, nil, true
	return &r
}

// ReplaceExplicitReceiver is replaceExplicitReceiver(explicitReceiver).
func (c *CallInfo) ReplaceExplicitReceiver(r *ExplicitReceiver) *CallInfo {
	n := *c
	n.ExplicitReceiver = r
	return &n
}

// WithReceiverAsArgument is withReceiverAsArgument(receiverExpression).
func (c *CallInfo) WithReceiverAsArgument(h Host, receiver CallArgument) *CallInfo {
	n := *c
	n.Arguments = append([]CallArgument{receiver}, c.Arguments...)
	n.ArgumentAtoms = append([]*Atom{createRawAtom(h, &receiver)}, c.ArgumentAtoms...)
	n.ImplicitInvokeMode = InvokeReceiverAsArgument
	return &n
}

// ForInvoke is CallInfo.copy(...) for the invoke function call of x.f().
func (c *CallInfo) ForInvoke(r ExplicitReceiver, candidateForCommonInvokeReceiver *Candidate) *CallInfo {
	n := *c
	n.ExplicitReceiver, n.Name, n.ImplicitInvokeMode, n.CandidateForCommonInvokeReceiver = &r, sema.KnownInvoke, InvokeRegular, candidateForCommonInvokeReceiver
	return &n
}

// LhsAsType is `info is CallableReferenceInfo && info.lhsAsType` (nil: none).
func (c *CallInfo) LhsAsType() *CallableReferenceLhsAsType {
	if c.CallableReference == nil {
		return nil
	}
	return c.CallableReference.LhsAsType
}

// OperatorToken is callInfo.operatorToken() ("": none).
func (c *CallInfo) OperatorToken() string {
	if c.Origin != hir.OriginOperator {
		return ""
	}
	return OperatorTokenByName(c.Name.String())
}

// OperatorTokenByName is the OperatorNameConventions.TOKENS_BY_OPERATOR_NAME subset used for
// diagnostics ("": none).
func OperatorTokenByName(name string) string { return operatorTokens[name] }

var operatorTokens = map[string]string{"plus": "+", "minus": "-", "times": "*", "div": "/", "rem": "%", "rangeTo": "..", "rangeUntil": "..<",
	"unaryPlus": "+", "unaryMinus": "-", "not": "!", "inc": "++", "dec": "--", "plusAssign": "+=", "minusAssign": "-=",
	"timesAssign": "*=", "divAssign": "/=", "remAssign": "%=", "contains": "in", "compareTo": "compareTo", "equals": "=="}
