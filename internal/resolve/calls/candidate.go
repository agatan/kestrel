package calls

// Port of Candidate.kt, CandidateCollector.kt, CheckerSink.kt and ResolutionDiagnostic.kt via
// crates/kestrel_resolve/src/calls/candidate.rs. A candidate is a shared pointer: atoms of outer
// calls and postponed atoms refer to it, and resolution stages and completion update it.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// SymbolKind is the kind of a candidate symbol (FirBasedSymbol<*>).
type SymbolKind uint8

const (
	SymbolCallable SymbolKind = iota + 1
	// SymbolClass: classifiers found by name in variable position (objects, companions,
	// classes).
	SymbolClass
	SymbolTypeParameter
	// SymbolErrorFunction is FirErrorFunctionSymbol of an error candidate.
	SymbolErrorFunction
	// SymbolErrorProperty is FirErrorPropertySymbol of an error candidate.
	SymbolErrorProperty
)

// CandidateSymbol is the symbol of a candidate.
type CandidateSymbol struct {
	Kind     SymbolKind
	Callable sema.CallableSymbol
	Class    sema.ClassSymbol
	Param    sema.TypeParamId
}

func CallableCandidate(c sema.CallableSymbol) CandidateSymbol {
	return CandidateSymbol{Kind: SymbolCallable, Callable: c}
}

// CallableOrZero is the callable of a callable symbol (0 otherwise).
func (s CandidateSymbol) CallableOrZero() sema.CallableSymbol {
	if s.Kind == SymbolCallable {
		return s.Callable
	}
	return 0
}

// IsFunction: symbol is FirFunctionSymbol (functions, constructors, accessors, anonymous
// functions).
func (s CandidateSymbol) IsFunction() bool {
	if s.Kind == SymbolCallable {
		switch s.Callable.Kind() {
		case sema.CallableFunction, sema.CallableConstructor, sema.CallablePropertyAccessor, sema.CallableAnonymousFunction:
			return true
		}
		return false
	}
	return s.Kind == SymbolErrorFunction
}

// IsVariable: symbol is FirVariableSymbol.
func (s CandidateSymbol) IsVariable() bool {
	if s.Kind == SymbolCallable {
		switch s.Callable.Kind() {
		case sema.CallableProperty, sema.CallableField, sema.CallableEnumEntry, sema.CallableLocalVariable, sema.CallableValueParameter,
			sema.CallableSyntheticProperty:
			return true
		}
		return false
	}
	return s.Kind == SymbolErrorProperty
}

// Name is the name of the symbol (for diagnostics; 0: none).
func (s CandidateSymbol) Name() sema.Name {
	switch s.Kind {
	case SymbolCallable:
		return s.Callable.Name()
	case SymbolClass:
		return s.Class.ClassId().ShortName()
	case SymbolTypeParameter:
		return s.Param.Name()
	}
	return 0
}

// ExplicitReceiverKind is ExplicitReceiverKind.
type ExplicitReceiverKind uint8

const (
	NoExplicitReceiver ExplicitReceiverKind = iota
	DispatchReceiverKind
	ExtensionReceiverKind
	BothReceivers
)

// ParamRef is a parameter of the candidate's function (FirValueParameter): an index into the
// value or context parameters of the signature.
type ParamRef struct {
	IsContext bool
	Index     uint32
}

func (p ParamRef) Get(sig *sema.Signature) *sema.ValueParam {
	if p.IsContext {
		return &sig.ContextParameters[p.Index]
	}
	return &sig.ValueParameters[p.Index]
}

// OriginScopeKind is the kind of scope a candidate came from.
type OriginScopeKind uint8

const (
	// OriginTypeScope: a FirTypeScope (member scopes of receivers): overridden members are known.
	OriginTypeScope OriginScopeKind = iota + 1
	OriginLocal
	// OriginImporting: an importing/package scope (IsDefaultStar: FirDefaultStarImportingScope).
	OriginImporting
	// OriginOther: static / nested classifier / other scopes.
	OriginOther
)

// OriginScope is originScope (Kind 0: none).
type OriginScope struct {
	Kind          OriginScopeKind
	Type          memberscope.TypeScope
	IsDefaultStar bool
}

// TypeArgumentMapping is TypeArgumentMapping (Mapped nil: NoExplicitArguments).
type TypeArgumentMapping struct {
	IsMapped bool
	Mapped   []TypeArgument
}

// SamConversionInfo is the SamConversionInfo of an argument.
type SamConversionInfo struct {
	FunctionType, SamType sema.TypeId
}

// FunctionConversionDescription is Candidate.FunctionConversionDescription.
type FunctionConversionDescription struct {
	IsFromSimpleToCustom           bool
	IsForUnitCoercion              bool
	ExpectedType                   sema.TypeId
	OriginalArgumentAsFunctionType sema.TypeId
}

// ResolvedCallArgumentKind is the ResolvedCallArgument kind.
type ResolvedCallArgumentKind struct {
	Kind ResolvedArgKind
	// VarargCount: Vararg(n).
	VarargCount int
}

type ResolvedArgKind uint8

const (
	ResolvedArgDefault ResolvedArgKind = iota
	ResolvedArgSimple
	ResolvedArgVararg
)

// MappedArgument is a mappedArguments entry of an adaptation.
type MappedArgument struct {
	Param ParamRef
	Kind  ResolvedCallArgumentKind
}

// CallableReferenceAdaptation is CallableReferenceAdaptation.
type CallableReferenceAdaptation struct {
	ArgumentTypes                  []sema.TypeId
	CoercionStrategyIsCoerceToUnit bool
	Defaults                       int
	MappedArguments                []MappedArgument
	// SuspendConversion is CustomConversion(kind): the function kind a non-suspend reference is
	// converted to (HasSuspendConversion false: none).
	SuspendConversion    sema.FunctionTypeKind
	HasSuspendConversion bool
}

// DiagnosticKind is the ResolutionDiagnostic subclass.
type DiagnosticKind uint8

const (
	DMixingNamedAndPositionArguments DiagnosticKind = iota
	DInferredEmptyIntersection
	DTooManyArguments
	DNamedArgumentNotAllowed
	DArgumentPassedTwice
	DVarargArgumentOutsideParentheses
	DNonVarargSpread
	DNoValueForParameter
	DNameNotFound
	DNameForAmbiguousParameter
	DInapplicableCandidate
	DWrongNumberOfTypeArguments
	DUnsuccessfulCallableReferenceArgument
	DErrorTypeInArguments
	DHiddenCandidate
	DVisibilityError
	DResolvedWithLowPriority
	DResolvedWithSynthetic
	DInapplicableWrongReceiver
	DInapplicableCompanionExtensionReceiver
	DReceiverIsNotAClass
	DNoCompanionObject
	DInvokeReceiverNoCompanionObject
	DInvokeOnHiddenCompanionObject
	DInapplicableUnsafeReceiver
	DLowerPriorityToPreserveCompatibility
	DLowerPriorityForDynamic
	DLowerPriorityForNumericClassConversion
	DCandidateChosenUsingOverloadResolutionByLambdaAnnotation
	DUnstableSmartCast
	DArgumentTypeMismatch
	DUnitReturnTypeLambdaContradictsExpectedType
	DNullForNotNullType
	DManyLambdaExpressionArguments
	DInfixCallOfNonInfixFunction
	DOperatorCallOfNonOperatorFunction
	DOperatorCallOfConstructor
	DInferenceError
	DUnsupported
	DNotFunctionAsOperator
	DDslScopeViolation
	DReceiverShadowedByContextParameter
	DNoReceiverAllowed
	DNoContextArgument
	DUnsupportedContextualDeclarationCall
	DAmbiguousContextArgument
	DResolutionResultOverridesOtherToPreserveCompatibility
	DAdaptedCallableReferenceIsUsedWithReflection
	DTypeParameterAsExpression
	DTypeVariableAsExplicitReceiver
	DCallToDeprecatedOverrideOfHidden
	DMissingInnerClassConstructorReceiver
	DImplicitPropertyTypeMakesBehaviorOrderDependant
	DInaccessibleOuterClassReceiver
	DInaccessibleFromClassHeader
	DUnsupportedCompanionBlockMemberCall
)

// ForbiddenNamedArgumentsTarget is ForbiddenNamedArgumentsTarget.
type ForbiddenNamedArgumentsTarget uint8

const (
	NonKotlinFunction ForbiddenNamedArgumentsTarget = iota
	InvokeOnFunctionType
	ExpectedClassMember
	InteropFunction
)

// Description is toString(): the description used in NAMED_ARGUMENTS_NOT_ALLOWED.
func (t ForbiddenNamedArgumentsTarget) Description() string {
	return [...]string{"non-Kotlin functions", "function types", "members of expected classes", "interop functions with ambiguous parameter names"}[t]
}

// ResolutionDiagnostic is a ResolutionDiagnostic (the fields used depend on Kind).
type ResolutionDiagnostic struct {
	Kind DiagnosticKind
	// Argument atom (mapping errors, type mismatches).
	Argument *Atom
	// Function of mapping errors and convention errors; Constructor of
	// OperatorCallOfConstructor.
	Function        sema.CallableSymbol
	ForbiddenTarget ForbiddenNamedArgumentsTarget
	Parameter       ParamRef
	DesiredCount    int
	// Symbol: WrongNumberOfTypeArguments, NotFunctionAsOperator, DslScopeViolation (callee),
	// ReceiverShadowedByContextParameter (callee).
	Symbol                   CandidateSymbol
	ExpectedType, ActualType sema.TypeId
	TargetType               sema.TypeId
	// Expr: UnstableSmartCast (argument), UnitReturnTypeLambdaContradictsExpectedType (lambda),
	// TypeVariableAsExplicitReceiver (explicit receiver).
	Expr                                   ExprRef
	IsCastToNotNull                        bool
	IsImplicitInvokeReceiver               bool
	IsMismatchDueToNullability             bool
	AnonymousFunctionIfReturnExpression    ExprRef
	HasAnonymousFunctionIfReturnExpression bool
	SystemHadContradiction                 bool
	LambdaType                             sema.TypeId
	WholeLambdaExpectedType                sema.TypeId
	InferenceError                         *inference.ConstraintSystemError
	Message                                string
	IsDispatchOfMemberExtension            bool
	CompatibleContextParameters            []sema.CallableSymbol
	TypeParameter                          sema.TypeParamId
	Class                                  sema.ClassSymbol
	IncompatibleTypes, CausingTypes        []sema.TypeId
	TypeVariable                           sema.TypeVarId
	EmptyKind                              ts.EmptyIntersectionTypeKind
	IsError                                bool
	// Callable: ImplicitPropertyTypeMakesBehaviorOrderDependant (symbol).
	Callable sema.CallableSymbol
}

// Diagnostic is a diagnostic without fields, shared by all its uses (a diagnostic is never
// changed once made).
func Diagnostic(k DiagnosticKind) *ResolutionDiagnostic { return &plainDiagnostics[k] }

var plainDiagnostics = func() (t [DUnsupportedCompanionBlockMemberCall + 1]ResolutionDiagnostic) {
	for i := range t {
		t[i].Kind = DiagnosticKind(i)
	}
	return t
}()

// OfInaccessibleReceiver is FirInaccessibleReceiverExpression.toInaccessibleReceiverDiagnostic()
// of an implicit receiver that produces an inapplicable candidate.
func OfInaccessibleReceiver(v *towerdata.ImplicitValue) *ResolutionDiagnostic {
	if v.Kind == towerdata.Inaccessible {
		switch v.InaccessibleKind {
		case hir.InaccessibleOuterClassOfNonInner:
			if v.Bound.Kind == towerdata.BoundClass {
				return &ResolutionDiagnostic{Kind: DInaccessibleOuterClassReceiver, Class: v.Bound.Class}
			}
		case hir.InaccessibleClassHeader:
			return Diagnostic(DInaccessibleFromClassHeader)
		}
	}
	panic(fmt.Sprintf("calls: not an inapplicable inaccessible receiver: %v", v))
}

// Applicability is applicability.
func (d *ResolutionDiagnostic) Applicability() inference.CandidateApplicability {
	switch d.Kind {
	case DMixingNamedAndPositionArguments, DNamedArgumentNotAllowed, DArgumentPassedTwice, DVarargArgumentOutsideParentheses, DNonVarargSpread,
		DInapplicableCandidate, DWrongNumberOfTypeArguments, DUnsuccessfulCallableReferenceArgument, DErrorTypeInArguments,
		DUnitReturnTypeLambdaContradictsExpectedType, DNullForNotNullType, DNoReceiverAllowed, DNoContextArgument,
		DUnsupportedContextualDeclarationCall, DAmbiguousContextArgument, DTypeParameterAsExpression, DMissingInnerClassConstructorReceiver,
		DInaccessibleOuterClassReceiver, DInaccessibleFromClassHeader, DUnsupportedCompanionBlockMemberCall, DInferredEmptyIntersection:
		return inference.Inapplicable
	case DTooManyArguments, DNoValueForParameter, DNameNotFound, DNameForAmbiguousParameter, DManyLambdaExpressionArguments:
		return inference.InapplicableArgumentsMappingError
	case DHiddenCandidate, DInvokeOnHiddenCompanionObject:
		return inference.Hidden
	case DVisibilityError:
		return inference.K2VisibilityError
	case DResolvedWithLowPriority, DLowerPriorityForDynamic, DLowerPriorityForNumericClassConversion:
		return inference.ResolvedLowPriority
	case DResolvedWithSynthetic:
		return inference.K2SyntheticResolved
	case DInapplicableWrongReceiver, DInapplicableCompanionExtensionReceiver, DReceiverIsNotAClass:
		return inference.InapplicableWrongReceiver
	case DNoCompanionObject:
		return inference.K2NoCompanionObject
	case DInvokeReceiverNoCompanionObject, DCandidateChosenUsingOverloadResolutionByLambdaAnnotation, DResolutionResultOverridesOtherToPreserveCompatibility,
		DCallToDeprecatedOverrideOfHidden, DImplicitPropertyTypeMakesBehaviorOrderDependant:
		return inference.Resolved
	case DInapplicableUnsafeReceiver:
		return inference.UnsafeCall
	case DLowerPriorityToPreserveCompatibility:
		return inference.ResolvedNeedPreserveCompatibility
	case DUnstableSmartCast:
		return inference.UnstableSmartcast
	case DArgumentTypeMismatch:
		if d.IsMismatchDueToNullability {
			return inference.UnsafeCall
		}
		return inference.Inapplicable
	case DInfixCallOfNonInfixFunction, DOperatorCallOfNonOperatorFunction, DOperatorCallOfConstructor:
		return inference.ConventionError
	case DInferenceError:
		return d.InferenceError.Applicability()
	case DUnsupported:
		return inference.K2Unsupported
	case DNotFunctionAsOperator:
		return inference.K2NotFunctionAsOperator
	}
	// DslScopeViolation, ReceiverShadowedByContextParameter, AdaptedCallableReferenceIsUsedWithReflection,
	// TypeVariableAsExplicitReceiver.
	return inference.ResolvedWithError
}

func (d *ResolutionDiagnostic) IsSuccess() bool { return d.Applicability().IsSuccess() }

// AllSuccessful is Collection<ResolutionDiagnostic>.allSuccessful.
func AllSuccessful(ds []*ResolutionDiagnostic) bool {
	for _, d := range ds {
		if !d.IsSuccess() {
			return false
		}
	}
	return true
}

// ArgumentParam is an argumentMapping entry.
type ArgumentParam struct {
	Argument *Atom
	Param    ParamRef
}

type exprConversion struct {
	Expr ExprRef
	D    FunctionConversionDescription
}

type exprSam struct {
	Expr ExprRef
	Info SamConversionInfo
}

type exprType struct {
	Expr ExprRef
	Type sema.TypeId
}

// Candidate is Candidate.
type Candidate struct {
	symbol           CandidateSymbol
	dispatchReceiver *Atom
	// GivenExtensionReceiver (nil: none).
	GivenExtensionReceiver *Atom
	ExplicitReceiverKind   ExplicitReceiverKind
	baseStorage            *inference.Storage
	systemArena            *inference.Arena
	system                 *inference.System
	// sessionHost, when set, is the host whose inference session the system asks for
	// baseConstraintStorageForCandidate when it is created (sessionBase); sessionWithPCLA: a
	// PCLA session's common system may be that base.
	sessionHost     Host
	sessionWithPCLA bool
	// CallInfo is shared with the other candidates of the call.
	CallInfo                                *CallInfo
	OriginScope                             OriginScope
	IsFromCompanionObjectTypeScope          bool
	IsFromOriginalTypeInPresenceOfSmartCast bool
	Session                                 *Session

	substitutor    ts.Substitutor
	substitutorSet bool
	freshVariables []sema.TypeVarId

	// extras are the fields of callable references, error candidates, conversions and PCLA,
	// allocated on first write (most candidates have none of them).
	extras *candidateExtras

	arguments                  []*Atom
	argumentMapping            []ArgumentParam
	argumentMappingSet         bool
	UsesCoercionToUnitInLambda bool
	NumDefaults                int
	TypeArgumentMapping        TypeArgumentMapping

	PostponedAtoms []*PostponedAtom

	lowestApplicability inference.CandidateApplicability
	diagnostics         []*ResolutionDiagnostic
	// diagnosticsBuf backs diagnostics while it is short (most candidates get one or two).
	diagnosticsBuf [2]*ResolutionDiagnostic

	chosenExtensionReceiver *Atom
	contextArguments        []*Atom
	contextArgumentsSet     bool
	// ExpectedContextParameterCountForInvoke (-1: none).
	ExpectedContextParameterCountForInvoke int

	WasExpectedTypeAddedAsEqualityForSyntheticCall bool
	HasVisibleBackingField                         bool
	PassedStages                                   int
	sourcesWereUpdated                             bool
}

// CandidateInit are the constructor arguments of a Candidate.
type CandidateInit struct {
	Symbol                 CandidateSymbol
	DispatchReceiver       *Atom
	GivenExtensionReceiver *Atom
	ExplicitReceiverKind   ExplicitReceiverKind
	// BaseStorage is the frozen storage of the factory's base system; Arena is where the
	// candidate's system is created.
	BaseStorage                             *inference.Storage
	Arena                                   *inference.Arena
	CallInfo                                *CallInfo
	OriginScope                             OriginScope
	IsFromCompanionObjectTypeScope          bool
	IsFromOriginalTypeInPresenceOfSmartCast bool
	Session                                 *Session
}

func NewCandidate(a *Arena, in CandidateInit) *Candidate {
	c := a.candidate()
	*c = Candidate{symbol: in.Symbol, dispatchReceiver: in.DispatchReceiver, GivenExtensionReceiver: in.GivenExtensionReceiver,
		chosenExtensionReceiver: in.GivenExtensionReceiver, ExplicitReceiverKind: in.ExplicitReceiverKind, baseStorage: in.BaseStorage, systemArena: in.Arena,
		CallInfo: in.CallInfo, OriginScope: in.OriginScope, IsFromCompanionObjectTypeScope: in.IsFromCompanionObjectTypeScope,
		IsFromOriginalTypeInPresenceOfSmartCast: in.IsFromOriginalTypeInPresenceOfSmartCast, Session: in.Session,
		lowestApplicability: inference.Resolved, ExpectedContextParameterCountForInvoke: -1}
	return c
}

// Symbol is symbol.
func (c *Candidate) Symbol() CandidateSymbol { return c.symbol }

// UpdateSymbol is updateSymbol (@UpdatingCandidateInvariants).
func (c *Candidate) UpdateSymbol(s CandidateSymbol) { c.symbol = s }

// System is system (created lazily from the base system).
func (c *Candidate) System() *inference.System {
	if c.system == nil {
		// The system is created on first use (the lazy Candidate.system): the inference session
		// is asked for its base storage then.
		base := c.sessionBase()
		c.sessionHost = nil
		s := c.Session.Inference.NewSystem(c.systemArena)
		if base != nil {
			s.SetBaseSystem(base)
			s.AddOtherSystem(c.baseStorage)
		} else {
			s.SetBaseSystem(c.baseStorage)
		}
		c.system = s
	}
	return c.system
}

// SystemInitialized is systemInitialized.
func (c *Candidate) SystemInitialized() bool { return c.system != nil }

// UsedOuterCS is usedOuterCs.
func (c *Candidate) UsedOuterCS() bool { return c.System().UsesOuterCS() }

// Errors are errors: the system's and the inference errors among the diagnostics.
func (c *Candidate) Errors() []*inference.ConstraintSystemError {
	e := append([]*inference.ConstraintSystemError(nil), c.System().Errors()...)
	for _, d := range c.diagnostics {
		if d.Kind == DInferenceError {
			e = append(e, d.InferenceError)
		}
	}
	return e
}

// Substitutor is substitutor (from declared type parameters to the fresh type variables).
func (c *Candidate) Substitutor() ts.Substitutor {
	if !c.substitutorSet {
		panic("calls: substitutor is not initialized yet")
	}
	return c.substitutor
}

func (c *Candidate) SubstitutorInitialized() bool { return c.substitutorSet }

// FreshVariables are freshVariables.
func (c *Candidate) FreshVariables() []sema.TypeVarId { return c.freshVariables }

// InitializeSubstitutorAndVariables is initializeSubstitutorAndVariables.
func (c *Candidate) InitializeSubstitutorAndVariables(s ts.Substitutor, vars []sema.TypeVarId) {
	c.substitutor, c.substitutorSet, c.freshVariables = s, true, vars
}

// UpdateSubstitutor is updateSubstitutor.
func (c *Candidate) UpdateSubstitutor(s ts.Substitutor) { c.substitutor, c.substitutorSet = s, true }

// InitializeCallableReferenceAdaptation is initializeCallableReferenceAdaptation.
func (c *Candidate) InitializeCallableReferenceAdaptation(a *CallableReferenceAdaptation, resultingType sema.TypeId) {
	x := c.extra()
	if x.callableReferenceAdaptationSet {
		panic("calls: callableReferenceAdaptation already initialized")
	}
	x.callableReferenceAdaptationSet = true
	if a != nil {
		c.NumDefaults = a.Defaults
	}
	x.callableReferenceAdaptation, x.resultingTypeForCallableReference = a, resultingType
}

func (c *Candidate) AddFunctionKindConversionOfArgument(e ExprRef, d FunctionConversionDescription) {
	x := c.extra()
	for i := range x.argumentsWithFunctionKindConversion {
		if x.argumentsWithFunctionKindConversion[i].Expr == e {
			x.argumentsWithFunctionKindConversion[i].D = d
			return
		}
	}
	x.argumentsWithFunctionKindConversion = append(x.argumentsWithFunctionKindConversion, exprConversion{e, d})
}

func (c *Candidate) SetSamConversionOfArgument(e ExprRef, info SamConversionInfo) {
	x := c.extra()
	for i := range x.samConversionInfosOfArguments {
		if x.samConversionInfosOfArguments[i].Expr == e {
			x.samConversionInfosOfArguments[i].Info = info
			return
		}
	}
	x.samConversionInfosOfArguments = append(x.samConversionInfosOfArguments, exprSam{e, info})
}

func (c *Candidate) MarkUseOfNumericClassConversion(e ExprRef, expected sema.TypeId) {
	x := c.extra()
	for i := range x.argumentsWithNumericClassConversion {
		if x.argumentsWithNumericClassConversion[i].Expr == e {
			x.argumentsWithNumericClassConversion[i].Type = expected
			return
		}
	}
	x.argumentsWithNumericClassConversion = append(x.argumentsWithNumericClassConversion, exprType{e, expected})
}

// UsesSamConversion is usesSamConversion.
func (c *Candidate) UsesSamConversion() bool { return len(c.read().samConversionInfosOfArguments) != 0 }

// UsesFunctionKindConversion is usesFunctionKindConversion.
func (c *Candidate) UsesFunctionKindConversion() bool {
	x := c.read()
	return len(x.argumentsWithFunctionKindConversion) != 0 || (x.callableReferenceAdaptation != nil && x.callableReferenceAdaptation.HasSuspendConversion)
}

// UsesNumericClassConversion is usesNumericClassConversion.
func (c *Candidate) UsesNumericClassConversion() bool {
	return len(c.read().argumentsWithNumericClassConversion) != 0
}

// candidateExtras are the rarely set fields of a candidate.
type candidateExtras struct {
	// resultingTypeForCallableReference: 0: none.
	resultingTypeForCallableReference sema.TypeId
	// errorSymbolType is the return type of the FirErrorFunction / FirErrorProperty of an
	// error candidate (0: none).
	errorSymbolType                     sema.TypeId
	callableReferenceAdaptation         *CallableReferenceAdaptation
	callableReferenceAdaptationSet      bool
	argumentsWithFunctionKindConversion []exprConversion
	samConversionInfosOfArguments       []exprSam
	argumentsWithNumericClassConversion []exprType
	// postponedPCLACalls are postponedPCLACalls.
	postponedPCLACalls []*Atom
	// lambdasAnalyzedWithPCLA are lambdasAnalyzedWithPCLA.
	lambdasAnalyzedWithPCLA []ExprRef
}

// noExtras are the extras of a candidate that has none (read only).
var noExtras candidateExtras

// extra is the candidate's extras for writing (allocated on first use).
func (c *Candidate) extra() *candidateExtras {
	if c.extras == nil {
		c.extras = &candidateExtras{}
	}
	return c.extras
}

// read is the candidate's extras for reading (never modify the result).
func (c *Candidate) read() *candidateExtras {
	if c.extras == nil {
		return &noExtras
	}
	return c.extras
}

// ResultingTypeForCallableReference is resultingTypeForCallableReference (0: none).
func (c *Candidate) ResultingTypeForCallableReference() sema.TypeId {
	return c.read().resultingTypeForCallableReference
}

// ErrorSymbolType is the return type of an error candidate's error symbol (0: none).
func (c *Candidate) ErrorSymbolType() sema.TypeId { return c.read().errorSymbolType }

// CallableReferenceAdaptation is callableReferenceAdaptation (nil: none).
func (c *Candidate) CallableReferenceAdaptation() *CallableReferenceAdaptation {
	return c.read().callableReferenceAdaptation
}

// ArgumentsWithFunctionKindConversion are argumentsWithFunctionKindConversion (shared).
func (c *Candidate) ArgumentsWithFunctionKindConversion() []exprConversion {
	return c.read().argumentsWithFunctionKindConversion
}

// SamConversionInfosOfArguments are samConversionInfosOfArguments (shared).
func (c *Candidate) SamConversionInfosOfArguments() []exprSam {
	return c.read().samConversionInfosOfArguments
}

// PostponedPCLACalls are postponedPCLACalls (shared).
func (c *Candidate) PostponedPCLACalls() []*Atom { return c.read().postponedPCLACalls }

// AddPostponedPCLACalls appends to postponedPCLACalls.
func (c *Candidate) AddPostponedPCLACalls(atoms ...*Atom) {
	x := c.extra()
	x.postponedPCLACalls = append(x.postponedPCLACalls, atoms...)
}

// LambdasAnalyzedWithPCLA are lambdasAnalyzedWithPCLA (shared).
func (c *Candidate) LambdasAnalyzedWithPCLA() []ExprRef { return c.read().lambdasAnalyzedWithPCLA }

// Arguments are arguments.
func (c *Candidate) Arguments() []*Atom {
	if !c.argumentMappingSet {
		panic("calls: argument list is not initialized yet")
	}
	return c.arguments
}

// ArgumentMappingInitialized is argumentMappingInitialized.
func (c *Candidate) ArgumentMappingInitialized() bool { return c.argumentMappingSet }

// ArgumentMapping is argumentMapping (ordered by arguments as written).
func (c *Candidate) ArgumentMapping() []ArgumentParam {
	if !c.argumentMappingSet {
		panic("calls: argument mapping is not initialized yet")
	}
	return c.argumentMapping
}

// InitializeArgumentMapping is initializeArgumentMapping.
func (c *Candidate) InitializeArgumentMapping(arguments []*Atom, mapping []ArgumentParam) {
	if c.argumentMappingSet {
		panic("calls: argument mapping already initialized")
	}
	c.arguments, c.argumentMapping, c.argumentMappingSet = arguments, mapping, true
}

// UpdateArgumentMapping is updateArgumentMapping.
func (c *Candidate) UpdateArgumentMapping(mapping []ArgumentParam) { c.argumentMapping = mapping }

// ReplaceArgumentPrefix is replaceArgumentPrefix(newArgumentPrefix).
func (c *Candidate) ReplaceArgumentPrefix(prefix []*Atom) {
	arguments, mapping := c.Arguments(), c.ArgumentMapping()
	n := len(prefix)
	newMapping := make([]ArgumentParam, 0, len(mapping))
	paramOf := func(a *Atom) (ParamRef, bool) {
		for _, m := range mapping {
			if m.Argument == a {
				return m.Param, true
			}
		}
		return ParamRef{}, false
	}
	for i, old := range arguments[:min(n, len(arguments))] {
		p, ok := paramOf(old)
		if !ok {
			panic("calls: unmapped prefix argument")
		}
		newMapping = append(newMapping, ArgumentParam{prefix[i], p})
	}
	for _, a := range arguments[n:] {
		if p, ok := paramOf(a); ok {
			newMapping = append(newMapping, ArgumentParam{a, p})
		}
	}
	c.arguments = append(append([]*Atom(nil), prefix...), arguments[n:]...)
	c.argumentMapping = newMapping
}

func (c *Candidate) AddPostponedAtom(a *PostponedAtom) {
	c.PostponedAtoms = append(c.PostponedAtoms, a)
}

// LowestApplicability is lowestApplicability / applicability.
func (c *Candidate) LowestApplicability() inference.CandidateApplicability {
	return c.lowestApplicability
}

func (c *Candidate) Diagnostics() []*ResolutionDiagnostic { return c.diagnostics }

// AddDiagnostic is addDiagnostic.
func (c *Candidate) AddDiagnostic(d *ResolutionDiagnostic) {
	a := d.Applicability()
	if c.diagnostics == nil {
		c.diagnostics = c.diagnosticsBuf[:0]
	}
	c.diagnostics = append(c.diagnostics, d)
	if a < c.lowestApplicability {
		c.lowestApplicability = a
	}
}

// IsSuccessful is isSuccessful.
func (c *Candidate) IsSuccessful() bool {
	return AllSuccessful(c.diagnostics) && (c.system == nil || !c.system.HasContradiction())
}

// DispatchReceiver is dispatchReceiver (nil: none).
func (c *Candidate) DispatchReceiver() *Atom        { return c.dispatchReceiver }
func (c *Candidate) SetDispatchReceiver(r *Atom)    { c.dispatchReceiver = r }
func (c *Candidate) ChosenExtensionReceiver() *Atom { return c.chosenExtensionReceiver }
func (c *Candidate) SetChosenExtensionReceiver(r *Atom) {
	c.chosenExtensionReceiver = r
}

// ContextArguments are contextArguments (false: null).
func (c *Candidate) ContextArguments() ([]*Atom, bool) {
	return c.contextArguments, c.contextArgumentsSet
}
func (c *Candidate) SetContextArguments(a []*Atom, ok bool) {
	c.contextArguments, c.contextArgumentsSet = a, ok
}

// UpdateSourcesOfReceivers is updateSourcesOfReceivers(): implicit receivers get the call
// site source when the results are written; only the one-shot contract is checked.
func (c *Candidate) UpdateSourcesOfReceivers() {
	if c.sourcesWereUpdated {
		panic("calls: sources of receivers updated twice")
	}
	c.sourcesWereUpdated = true
}

// Signature is the signature of a callable candidate (nil: none).
func (c *Candidate) Signature() *sema.Signature {
	if c.symbol.Kind != SymbolCallable {
		return nil
	}
	s, _ := c.symbol.Callable.Data().Signature.Get()
	return s
}

// DoesResolutionResultOverrideOtherToPreserveCompatibility is
// doesResolutionResultOverrideOtherToPreserveCompatibility().
func (c *Candidate) DoesResolutionResultOverrideOtherToPreserveCompatibility() bool {
	for _, d := range c.diagnostics {
		if d.Kind == DResolutionResultOverridesOtherToPreserveCompatibility {
			return true
		}
	}
	return false
}

func (c *Candidate) String() string {
	ok := "FAIL"
	if c.IsSuccessful() {
		ok = "OK"
	}
	return fmt.Sprintf("%s(%d/%d): %+v", ok, c.PassedStages, len(c.CallInfo.CallKind.ResolutionSequence()), c.symbol)
}

// ----------------------------------------------------------------------------- sink

// CheckerSink is CheckerSink / CheckerSinkImpl: a stage returns false when it should stop
// (stopOnFirstError && !candidate.isSuccessful), emulating the coroutine suspension of the
// stage runner.
type CheckerSink struct {
	Candidate        *Candidate
	StopOnFirstError bool
}

func (s *CheckerSink) ReportDiagnostic(d *ResolutionDiagnostic) { s.Candidate.AddDiagnostic(d) }

// NeedYielding is needYielding.
func (s *CheckerSink) NeedYielding() bool { return s.StopOnFirstError && !s.Candidate.IsSuccessful() }

// YieldIfNeed is yieldIfNeed(): false to stop the stage.
func (s *CheckerSink) YieldIfNeed() bool { return !s.NeedYielding() }

// YieldDiagnostic is yieldDiagnostic(d): false to stop the stage.
func (s *CheckerSink) YieldDiagnostic(d *ResolutionDiagnostic) bool {
	s.ReportDiagnostic(d)
	return s.YieldIfNeed()
}

// ----------------------------------------------------------------------------- collector

// CandidateCollector is CandidateCollector.
type CandidateCollector struct {
	candidates []*Candidate
	// candidatesBuf backs the first candidates (most calls collect one or two); dropping them
	// moves to a fresh slice, so a view taken before is never overwritten.
	candidatesBuf            [2]*Candidate
	CurrentApplicability     inference.CandidateApplicability
	bestGroup                TowerGroup
	MetInapplicableCandidate bool
	ForwardedDiagnostics     []*ResolutionDiagnostic
	// touched: a candidate or forwarded diagnostic ever reached the collector (also when a
	// later data set or successful level dropped it; KESTREL_VERIFY_TOWER_FUSION).
	touched bool
}

func NewCandidateCollector(a *Arena) *CandidateCollector {
	c := a.collector()
	c.CurrentApplicability, c.bestGroup = inference.Hidden, LastTowerGroup()
	c.candidates = c.candidatesBuf[:0]
	return c
}

func (c *CandidateCollector) AddForwardedDiagnostic(d *ResolutionDiagnostic) {
	c.touched = true
	c.ForwardedDiagnostics = append(c.ForwardedDiagnostics, d)
}

// NewDataSet is newDataSet().
func (c *CandidateCollector) NewDataSet() {
	c.candidates, c.CurrentApplicability, c.bestGroup, c.ForwardedDiagnostics, c.MetInapplicableCandidate = nil, inference.Hidden, LastTowerGroup(), nil, false
}

// ConsumeProcessedCandidate is consumeCandidate(group, candidate, context) after the stage
// runner processed the candidate.
func (c *CandidateCollector) ConsumeProcessedCandidate(group TowerGroup, candidate *Candidate, a inference.CandidateApplicability) inference.CandidateApplicability {
	c.touched = true
	if a == inference.Inapplicable {
		c.MetInapplicableCandidate = true
	}
	if a > c.CurrentApplicability || (a == c.CurrentApplicability && group.Less(c.bestGroup)) {
		if a >= inference.ResolvedLowPriority {
			c.DropOldCandidates()
		}
		if c.CurrentApplicability == inference.ResolvedNeedPreserveCompatibility && a > c.CurrentApplicability {
			candidate.AddDiagnostic(Diagnostic(DResolutionResultOverridesOtherToPreserveCompatibility))
		}
		c.CurrentApplicability, c.bestGroup = a, group
	}
	if (a == c.CurrentApplicability && group.Equal(c.bestGroup)) || c.CurrentApplicability < inference.ResolvedLowPriority {
		c.candidates = append(c.candidates, candidate)
	}
	return a
}

// BestCandidates is bestCandidates().
func (c *CandidateCollector) BestCandidates() []*Candidate { return c.candidates }

// ShouldStopAtTheGroup is shouldStopAtTheGroup(group).
func (c *CandidateCollector) ShouldStopAtTheGroup(group TowerGroup) bool {
	return c.ShouldStopResolve() && c.bestGroup.Less(group)
}

// DropOldCandidates is dropOldCandidates().
func (c *CandidateCollector) DropOldCandidates() { c.candidates = nil }

// ShouldStopResolve is shouldStopResolve.
func (c *CandidateCollector) ShouldStopResolve() bool {
	return c.CurrentApplicability.ShouldStopResolve()
}

// IsSuccess is isSuccess.
func (c *CandidateCollector) IsSuccess() bool { return c.CurrentApplicability.IsSuccess() }
