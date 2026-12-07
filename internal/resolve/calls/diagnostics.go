package calls

// Call resolution diagnostics: the call-related ConeDiagnostics of ConeDiagnostics.kt and
// createConeDiagnosticForCandidateWithError of errorCandidateUtils.kt, via
// crates/kestrel_resolve/src/calls/diagnostics.rs. Their conversion to FirErrors
// (coneDiagnosticToFirDiagnostic.kt) belongs to body resolution, which reports them.

import (
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
)

// ConeCallDiagnosticKind tags a ConeCallDiagnostic.
type ConeCallDiagnosticKind uint8

const (
	// ConeUnresolvedName is ConeUnresolvedNameError (Name, OperatorToken, ReceiverType).
	ConeUnresolvedName ConeCallDiagnosticKind = iota
	// ConeHiddenCandidate is ConeHiddenCandidateError (Candidate).
	ConeHiddenCandidate
	// ConeVisibility is ConeVisibilityError (Candidate).
	ConeVisibility
	// ConeInapplicableWrongReceiver is ConeInapplicableWrongReceiver (Candidates).
	ConeInapplicableWrongReceiver
	// ConeNoCompanionObject is ConeNoCompanionObject (Candidate).
	ConeNoCompanionObject
	// ConeTypeParameterInQualifiedAccess is ConeTypeParameterInQualifiedAccess (Candidate).
	ConeTypeParameterInQualifiedAccess
	// ConeInapplicableCandidate is ConeInapplicableCandidateError (Applicability, Candidate).
	ConeInapplicableCandidate
	// ConeAmbiguity is ConeAmbiguityError (Name, Applicability, Candidates with their errors in
	// CandidateErrors).
	ConeAmbiguity
	// ConeFunctionCallExpected is ConeFunctionCallExpectedError (Name, HasValueParameters,
	// Original).
	ConeFunctionCallExpected
	// ConeFunctionExpected is ConeFunctionExpectedError (Expression, Type).
	ConeFunctionExpected
	// ConeResolutionToClassifier is ConeResolutionToClassifierError (Candidate, Class).
	ConeResolutionToClassifier
	// ConeNoConstructor is ConeNoConstructorError.
	ConeNoConstructor
	// ConeUnsupported is ConeUnsupported (Message).
	ConeUnsupported
	// ConeIllegalAnnotation is ConeIllegalAnnotationError (Name).
	ConeIllegalAnnotation
	// ConeErroneousDelegatedConstructorCall is ConeSimpleDiagnostic("Erroneous delegated
	// constructor call", UnresolvedSupertype).
	ConeErroneousDelegatedConstructorCall
)

// ConeCallDiagnostic is a call-related ConeDiagnostic (the fields used depend on Kind).
type ConeCallDiagnostic struct {
	Kind          ConeCallDiagnosticKind
	Name          sema.Name
	OperatorToken string
	ReceiverType  sema.TypeId // 0: none
	Candidate     *Candidate
	Candidates    []*Candidate
	// CandidateErrors are the errors of Candidates (Ambiguity; nil entries: none).
	CandidateErrors    []*ConeCallDiagnostic
	Applicability      inference.CandidateApplicability
	HasValueParameters bool
	Original           *ConeCallDiagnostic
	Expression         string
	Type               sema.TypeId
	Class              sema.ClassSymbol
	Message            string
}

// IsUnresolvedOrHidden is `is ConeUnresolvedError` (unresolved names and hidden candidates get
// an error candidate).
func (d *ConeCallDiagnostic) IsUnresolvedOrHidden() bool {
	return d.Kind == ConeUnresolvedName || d.Kind == ConeHiddenCandidate
}

// CreateConeDiagnosticForCandidateWithError is createConeDiagnosticForCandidateWithError(
// applicability, candidate).
func CreateConeDiagnosticForCandidateWithError(a inference.CandidateApplicability, c *Candidate) *ConeCallDiagnostic {
	switch a {
	case inference.Hidden:
		return &ConeCallDiagnostic{Kind: ConeHiddenCandidate, Candidate: c}
	case inference.K2VisibilityError:
		return &ConeCallDiagnostic{Kind: ConeVisibility, Candidate: c}
	case inference.InapplicableWrongReceiver:
		return &ConeCallDiagnostic{Kind: ConeInapplicableWrongReceiver, Candidates: []*Candidate{c}}
	case inference.K2NoCompanionObject:
		return &ConeCallDiagnostic{Kind: ConeNoCompanionObject, Candidate: c}
	case inference.K2Unsupported:
		message := ""
		for _, d := range c.Diagnostics() {
			if d.Kind == DUnsupported {
				message = d.Message
				break
			}
		}
		return &ConeCallDiagnostic{Kind: ConeUnsupported, Message: message}
	}
	for _, d := range c.Diagnostics() {
		if d.Kind == DTypeParameterAsExpression {
			return &ConeCallDiagnostic{Kind: ConeTypeParameterInQualifiedAccess, Candidate: c}
		}
	}
	return &ConeCallDiagnostic{Kind: ConeInapplicableCandidate, Applicability: a, Candidate: c}
}

// IsUnresolvedName is `is ConeUnresolvedNameError`.
func (d *ConeCallDiagnostic) IsUnresolvedName() bool { return d.Kind == ConeUnresolvedName }

var diagnosticKindNames = [...]string{
	"MixingNamedAndPositionArguments",
	"InferredEmptyIntersection",
	"TooManyArguments",
	"NamedArgumentNotAllowed",
	"ArgumentPassedTwice",
	"VarargArgumentOutsideParentheses",
	"NonVarargSpread",
	"NoValueForParameter",
	"NameNotFound",
	"NameForAmbiguousParameter",
	"InapplicableCandidate",
	"WrongNumberOfTypeArguments",
	"UnsuccessfulCallableReferenceArgument",
	"ErrorTypeInArguments",
	"HiddenCandidate",
	"VisibilityError",
	"ResolvedWithLowPriority",
	"ResolvedWithSynthetic",
	"InapplicableWrongReceiver",
	"InapplicableCompanionExtensionReceiver",
	"ReceiverIsNotAClass",
	"NoCompanionObject",
	"InvokeReceiverNoCompanionObject",
	"InvokeOnHiddenCompanionObject",
	"InapplicableUnsafeReceiver",
	"LowerPriorityToPreserveCompatibility",
	"LowerPriorityForDynamic",
	"LowerPriorityForNumericClassConversion",
	"CandidateChosenUsingOverloadResolutionByLambdaAnnotation",
	"UnstableSmartCast",
	"ArgumentTypeMismatch",
	"UnitReturnTypeLambdaContradictsExpectedType",
	"NullForNotNullType",
	"ManyLambdaExpressionArguments",
	"InfixCallOfNonInfixFunction",
	"OperatorCallOfNonOperatorFunction",
	"OperatorCallOfConstructor",
	"InferenceError",
	"Unsupported",
	"NotFunctionAsOperator",
	"DslScopeViolation",
	"ReceiverShadowedByContextParameter",
	"NoReceiverAllowed",
	"NoContextArgument",
	"UnsupportedContextualDeclarationCall",
	"AmbiguousContextArgument",
	"ResolutionResultOverridesOtherToPreserveCompatibility",
	"AdaptedCallableReferenceIsUsedWithReflection",
	"TypeParameterAsExpression",
	"TypeVariableAsExplicitReceiver",
	"CallToDeprecatedOverrideOfHidden",
	"MissingInnerClassConstructorReceiver",
	"ImplicitPropertyTypeMakesBehaviorOrderDependant",
	"InaccessibleOuterClassReceiver",
	"InaccessibleFromClassHeader",
	"UnsupportedCompanionBlockMemberCall",
}

func (k DiagnosticKind) String() string { return diagnosticKindNames[k] }

var coneCallDiagnosticKindNames = [...]string{"UnresolvedName", "HiddenCandidate", "Visibility", "InapplicableWrongReceiver", "NoCompanionObject",
	"TypeParameterInQualifiedAccess", "InapplicableCandidate", "Ambiguity", "FunctionCallExpected", "FunctionExpected", "ResolutionToClassifier", "NoConstructor",
	"Unsupported", "IllegalAnnotation", "ErroneousDelegatedConstructorCall"}

// String is the name of the Rust variant.
func (k ConeCallDiagnosticKind) String() string { return coneCallDiagnosticKindNames[k] }
