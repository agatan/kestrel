package body

// ConeDiagnostics created by body resolution: port of the body-resolution part of
// ConeDiagnostics.kt and ConeSimpleDiagnostic.kt of kotlinc 2.4.21 (Kotlin project, Apache
// License 2.0), via crates/kestrel_resolve/src/body/cone.rs. Diagnostics of call resolution are
// created by the calls package and wrapped here.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// DiagnosticKind is DiagnosticKind of ConeSimpleDiagnostic.
type DiagnosticKind uint8

const (
	DkExpressionExpected DiagnosticKind = iota
	DkNotLoopLabel
	DkJumpOutsideLoop
	DkVariableExpected
	DkReturnNotAllowed
	DkUnresolvedLabel
	DkAmbiguousLabel
	DkLabelNameClash
	DkNotAFunctionLabel
	DkNoThis
	DkIllegalConstExpression
	DkIllegalSelector
	DkNoReceiverAllowed
	DkIllegalUnderscore
	DkDeserializationError
	DkInferenceError
	DkRecursionInImplicitTypes
	DkJava
	DkSuperNotAllowed
	DkValueParameterWithNoTypeAnnotation
	DkIllegalProjectionUsage
	DkMissingStdlibClass
	DkNotASupertype
	DkSuperNotAvailable
	DkLoopInSupertype
	DkUnresolvedSupertype
	DkUnresolvedExpandedType
	DkIsEnumEntry
	DkEnumEntryAsType
	DkOther
)

// ConeKind tags a ConeDiagnostic.
type ConeKind uint8

const (
	// ConeSimple is ConeSimpleDiagnostic(Reason, Simple).
	ConeSimple ConeKind = iota
	// ConeUnresolvedReference (Name).
	ConeUnresolvedReference
	// ConeUnresolvedSymbol (Class).
	ConeUnresolvedSymbol
	// ConeUnresolvedName (Name, OperatorToken/HasOperatorToken).
	ConeUnresolvedNameKind
	ConeVariableExpected
	// ConeInstanceAccessBeforeSuperCall (Reason: the target).
	ConeInstanceAccessBeforeSuperCall
	// ConeInaccessibleOuterClass (ClassSym).
	ConeInaccessibleOuterClass
	// ConeTypeParameterInQualifiedAccess (Param).
	ConeTypeParameterInQualifiedAccessKind
	// ConeNoCompanionObject (ClassSym).
	ConeNoCompanionObjectKind
	// ConeLocalVariableNoTypeOrInitializer (Callable).
	ConeLocalVariableNoTypeOrInitializer
	// ConeUnknownLambdaParameterType (IsReturnType).
	ConeUnknownLambdaParameterType
	// ConeNotFunctionAsOperator (Symbol).
	ConeNotFunctionAsOperator
	// ConeTypeMismatch (Lower, Upper).
	ConeTypeMismatch
	// ConeFunctionExpected (Reason: the expression, Lower: the type).
	ConeFunctionExpectedKind
	// ConeUnsupported (Reason).
	ConeUnsupportedKind
	// ConeNoTypeArgumentsOnRhs (Expected, Reason: the star projected class).
	ConeNoTypeArgumentsOnRhs
	// ConeContractDescription (Reason).
	ConeContractDescription
	// ConeAmbiguousSuper (Types).
	ConeAmbiguousSuper
	ConeCallToDeprecatedOverrideOfHidden
	ConeInvisibleSetter
	ConeResolvedToCompanionObjectWasRecentlyFixed
	// ConeCannotInferValueParameterType (Name: the parameter, 0 for none; TopLevelLambda).
	ConeCannotInferValueParameterTypeKind
	ConeCannotInferReceiverParameterTypeKind
	// ConeCannotInferTypeParameterType (Param).
	ConeCannotInferTypeParameterTypeKind
	// ConeCall is a diagnostic of call resolution (Call).
	ConeCall
)

// ConeDiagnostic is ConeDiagnostic (the fields used depend on Kind).
type ConeDiagnostic struct {
	Kind             ConeKind
	Simple           DiagnosticKind
	Reason           string
	Name             sema.Name
	OperatorToken    string
	HasOperatorToken bool
	Class            sema.ClassId
	ClassSym         sema.ClassSymbol
	Param            sema.TypeParamId
	Callable         sema.CallableSymbol
	IsReturnType     bool
	Symbol           hir.ResolvedSymbol
	Lower, Upper     sema.TypeId
	Expected         int
	Types            []sema.TypeId
	Call             *CallDiagnostic
	TopLevelLambda   bool
	// errorReferenceOriginal is the call diagnostic of an error reference with a candidate
	// (FirErrorReferenceWithCandidate) this one was rendered from: completion keeps it.
	errorReferenceOriginal *pendingErrorReferenceDiagnostic
}

// coneOfErrorType is the diagnostic of an error type for the cone diagnostics the Go port keeps
// in sema.ErrorKind (false for the others).
func coneOfErrorType(t sema.TypeId) (ConeDiagnostic, bool) {
	if t.Kind() != sema.KError {
		return ConeDiagnostic{}, false
	}
	switch e := t.Data().Error(); {
	case (e.Tag == sema.ErrUninferred || e.Tag == sema.ErrCannotInferTypeParameterType) && e.Param != 0:
		return ConeDiagnostic{Kind: ConeCannotInferTypeParameterTypeKind, Param: e.Param}, true
	case e.Tag == sema.ErrCannotInferValueParameterType:
		return ConeDiagnostic{Kind: ConeCannotInferValueParameterTypeKind, Name: e.Name, TopLevelLambda: e.TopLevelLambda}, true
	case e.Tag == sema.ErrOther && e.Text == calls.CannotInferReceiverParameterType:
		return ConeDiagnostic{Kind: ConeCannotInferReceiverParameterTypeKind}, true
	}
	return ConeDiagnostic{}, false
}

func simpleCone(reason string, kind DiagnosticKind) ConeDiagnostic {
	return ConeDiagnostic{Kind: ConeSimple, Reason: reason, Simple: kind}
}

// CallDiagnostic is a call-resolution diagnostic converted when it was created
// (coneDiagnosticToFirDiagnostic of candidate diagnostics needs the candidate, which does not
// outlive call resolution).
type CallDiagnostic struct {
	Factory     string
	Args        []string
	Positioning resolver.Positioning
	// Source is the source the diagnostic is reported on (HasSource false: the error node's).
	Source    sema.Source
	HasSource bool
	Severity  resolver.Severity
	// Repeat is resolver.Diagnostic.Repeat.
	Repeat uint8
	// IsUnresolvedName: created from a ConeUnresolvedNameError (receivers with it cannot be
	// resolved: ErrorNodeDiagnosticCollectorComponent.cannotBeResolved).
	IsUnresolvedName bool
	// HasPropertyCandidate: a ConeDiagnosticWithCandidates with a property among its candidates
	// (FirReassignmentAndInvisibleSetterChecker.isConflictingError).
	HasPropertyCandidate bool
	// Delegate is what FirDelegatedPropertyChecker reports instead (nil: other calls).
	Delegate *DelegateCallError
	// Convention is the kind for the checkers of desugared convention calls (nil: other calls).
	Convention *ConventionCallError
	// DefaultDiagnostics are ConeDiagnostic.toFirDiagnostics of a convention call's diagnostic.
	DefaultDiagnostics []resolver.Diagnostic
	// ExtraDiagnostics are the other diagnostics of toFirDiagnostics, reported with this one.
	ExtraDiagnostics []resolver.Diagnostic
}

// ConventionCallErrorKind tags a ConventionCallError.
type ConventionCallErrorKind uint8

const (
	ConvUnresolvedName ConventionCallErrorKind = iota
	ConvHiddenCandidate
	// ConvInapplicableWrongReceiver (Candidates).
	ConvInapplicableWrongReceiver
	// ConvAmbiguity (IsSuccess, Candidates).
	ConvAmbiguity
	// ConvInapplicableCandidate (Candidate, Problems, SystemHasContradiction).
	ConvInapplicableCandidate
	// ConvVisibility (Args).
	ConvVisibility
	ConvOther
)

// ConventionCallError is the kind of the ConeDiagnostic of an iterator() / hasNext() / next() /
// componentN() call and what FirForLoopChecker and FirDestructuringDeclarationChecker render of
// its candidates.
type ConventionCallError struct {
	Kind                   ConventionCallErrorKind
	Candidates             string
	IsSuccess              bool
	Candidate              string
	Problems               []InapplicableCandidateProblem
	SystemHasContradiction bool
	Args                   []string
}

// InapplicableCandidateProblem is a diagnostic of an inapplicable candidate of a for loop
// convention call: InapplicableUnsafeReceiver(Type) or OperatorCallOfNonOperatorFunction
// (NonOperator, rendered).
type InapplicableCandidateProblem struct {
	UnsafeReceiver sema.TypeId
	NonOperator    string
}

// DelegateCallErrorKind tags a DelegateCallError.
type DelegateCallErrorKind uint8

const (
	DelegateMissing DelegateCallErrorKind = iota
	DelegateAmbiguity
	DelegateNoneApplicable
)

// DelegateCallError is the diagnostic of getValue / setValue calls that
// FirDelegatedPropertyChecker reports on the delegate (Candidates rendered).
type DelegateCallError struct {
	Kind       DelegateCallErrorKind
	Candidates string
}

// IsConventionCallSource: FirForLoopChecker or FirDestructuringDeclarationChecker report the
// diagnostics of a call with this source.
func IsConventionCallSource(s sema.Source) bool {
	return s.Kind == sema.SrcDesugared && (s.D == sema.DDesugaredForLoop || s.D == sema.DDesugaredComponentFunctionCall)
}

// IsDelegatedPropertyAccessor is source.kind is KtFakeSourceElementKind.DelegatedPropertyAccessor.
func IsDelegatedPropertyAccessor(s sema.Source) bool {
	if s.Kind != sema.SrcDesugared {
		return false
	}
	switch s.D {
	case sema.DDelegatedPropertyGetter, sema.DDelegatedPropertySetter, sema.DDelegatedPropertySetterValueParameter, sema.DDelegatedPropertyDelegateExpression:
		return true
	}
	return false
}

// ReasonText is ConeDiagnostic.reason (for error type rendering and debugging).
func (d *ConeDiagnostic) ReasonText() string {
	switch d.Kind {
	case ConeSimple, ConeUnsupportedKind, ConeContractDescription:
		return d.Reason
	case ConeUnresolvedReference:
		return "Unresolved reference: " + d.Name.String()
	case ConeUnresolvedSymbol:
		return "Symbol not found for " + d.Class.String()
	case ConeUnresolvedNameKind:
		return "Unresolved name: " + d.Name.String()
	case ConeVariableExpected:
		return "Variable expected"
	case ConeInstanceAccessBeforeSuperCall:
		return "Cannot access ''" + d.Reason + "'' before the instance has been initialized"
	case ConeInaccessibleOuterClass:
		return "Cannot access outer class ''" + d.ClassSym.ClassId().String() + "'' of non-inner class"
	case ConeTypeParameterInQualifiedAccessKind:
		return "Type parameter $" + d.Param.Name().String() + " in qualified access"
	case ConeNoCompanionObjectKind:
		return "Classifier ''" + d.ClassSym.ClassId().String() + "'' does not have a companion object"
	case ConeLocalVariableNoTypeOrInitializer:
		return "Cannot infer variable type without initializer / getter / delegate: " + d.Callable.Name().String()
	case ConeUnknownLambdaParameterType:
		if d.IsReturnType {
			return "Cannot infer lambda return type"
		}
		return "Cannot infer lambda parameter type"
	case ConeNotFunctionAsOperator:
		var n string
		switch d.Symbol.Kind {
		case hir.SymCallable:
			n = d.Symbol.Callable.Name().String()
		case hir.SymClass:
			n = d.Symbol.Class.ClassId().ShortName().String()
		default:
			n = fmt.Sprintf("%v", d.Symbol)
		}
		return "Function is expected as operator: " + n
	case ConeTypeMismatch:
		return "Type mismatch: " + sema.RenderType(d.Lower) + " </: " + sema.RenderType(d.Upper)
	case ConeFunctionExpectedKind:
		return "Expression ''" + d.Reason + "'' of type " + sema.RenderType(d.Lower) + " cannot be invoked as a function"
	case ConeNoTypeArgumentsOnRhs:
		return fmt.Sprintf("%d type arguments expected", d.Expected)
	case ConeAmbiguousSuper:
		return "Ambiguous supertype"
	case ConeCall:
		return d.Call.Factory + " " + debugStrings(d.Call.Args)
	case ConeCallToDeprecatedOverrideOfHidden:
		return "Call to deprecated override of hidden"
	case ConeInvisibleSetter:
		return "Invisible setter"
	case ConeResolvedToCompanionObjectWasRecentlyFixed:
		return "Resolved to companion object was recently fixed"
	case ConeCannotInferValueParameterTypeKind:
		return "Cannot infer type for parameter " + d.Name.String()
	case ConeCannotInferReceiverParameterTypeKind:
		return "Cannot infer type for receiver parameter"
	case ConeCannotInferTypeParameterTypeKind:
		return "Cannot infer type for type parameter " + d.Param.Name().String()
	}
	panic("body: unknown cone diagnostic")
}

// debugStrings renders strings like Rust's {:?} of a Vec<String>.
func debugStrings(xs []string) string {
	out := "["
	for i, x := range xs {
		if i > 0 {
			out += ", "
		}
		out += fmt.Sprintf("%q", x)
	}
	return out + "]"
}

// MakesReceiverUnresolvable: the diagnostics ErrorNodeDiagnosticCollectorComponent.cannotBeResolved
// looks for on the error type of a receiver.
func (d *ConeDiagnostic) MakesReceiverUnresolvable() bool {
	switch d.Kind {
	case ConeCall:
		return d.Call.IsUnresolvedName
	case ConeUnresolvedNameKind, ConeInstanceAccessBeforeSuperCall, ConeAmbiguousSuper:
		return true
	case ConeSimple:
		switch d.Simple {
		case DkNotASupertype, DkSuperNotAvailable, DkUnresolvedLabel, DkAmbiguousLabel:
			return true
		}
	}
	return false
}

// SimpleKind is ConeSimpleDiagnostic.kind (false for other diagnostics).
func (d *ConeDiagnostic) SimpleKind() (DiagnosticKind, bool) {
	if d.Kind == ConeSimple {
		return d.Simple, true
	}
	return 0, false
}
