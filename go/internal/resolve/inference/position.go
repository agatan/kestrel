package inference

import (
	"fmt"

	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// ElementRef is an opaque reference to a FIR-like element of the body being resolved
// (argument expression, explicit type argument, anonymous function, receiver, call), defined
// by body resolution.
type ElementRef uint32

// PositionKind is the ConstraintPosition subclass.
type PositionKind uint8

const (
	// PosExplicitTypeParameter is ConeExplicitTypeParameterConstraintPosition (Element: the
	// type argument).
	PosExplicitTypeParameter PositionKind = iota
	// PosInjectedAnotherStubType (Element: the builder inference lambda).
	PosInjectedAnotherStubType
	// PosBuilderInferenceSubstitution (Element: the builder inference lambda; Initial;
	// Flag: isFromNotSubstitutedDeclaredUpperBound).
	PosBuilderInferenceSubstitution
	PosExpectedType
	PosDeclaredUpperBound
	// PosCallableReference (Element: the call).
	PosCallableReference
	// PosReceiver (Element: the receiver).
	PosReceiver
	// PosSemiFixVariable / PosFixVariable (Variable).
	PosSemiFixVariable
	PosFixVariable
	// PosKnownTypeParameter (Type: the type argument).
	PosKnownTypeParameter
	// PosRegularArgument is ConeArgumentConstraintPosition (Element: the argument).
	PosRegularArgument
	// PosLambdaArgument is ConeRegularLambdaArgumentConstraintPosition (Flag false) or
	// ConeLambdaArgumentConstraintPositionWithCoercionToUnit (Flag true); Element: the
	// anonymous function; ReturnExpression (HasReturnExpression).
	PosLambdaArgument
	// PosDelegatedProperty (Element: the top level call).
	PosDelegatedProperty
	// PosIncorporation (Incorporation).
	PosIncorporation
	PosBuilderInference
	PosProvideDelegateFixation
	PosThrowableUpperBoundAllowingToFixIntoIt
	PosSimpleConstraintSystem
)

// ConstraintPosition is ConstraintPosition with its FIR subclasses (a flat value; the fields
// used depend on Kind).
type ConstraintPosition struct {
	Kind                PositionKind
	Element             ElementRef
	ReturnExpression    ElementRef
	HasReturnExpression bool
	Flag                bool
	Variable            sema.TypeVarId
	Type                sema.TypeId
	Initial             *InitialConstraint
	Incorporation       IncorporationConstraintPosition
}

func Position(kind PositionKind) ConstraintPosition { return ConstraintPosition{Kind: kind} }

// ArgumentPosition is ConeArgumentConstraintPosition(argument).
func ArgumentPosition(argument ElementRef) ConstraintPosition {
	return ConstraintPosition{Kind: PosRegularArgument, Element: argument}
}

// FixVariablePosition is ConeFixVariableConstraintPosition(variable).
func FixVariablePosition(v sema.TypeVarId) ConstraintPosition {
	return ConstraintPosition{Kind: PosFixVariable, Variable: v}
}

// IsOnlyInputType: this is OnlyInputTypeConstraintPosition.
func (p *ConstraintPosition) IsOnlyInputType() bool {
	switch p.Kind {
	case PosExplicitTypeParameter, PosInjectedAnotherStubType, PosBuilderInferenceSubstitution, PosExpectedType, PosCallableReference, PosReceiver,
		PosRegularArgument:
		return true
	case PosLambdaArgument:
		return !p.Flag
	}
	return false
}

func (p *ConstraintPosition) IsDeclaredUpperBound() bool { return p.Kind == PosDeclaredUpperBound }
func (p *ConstraintPosition) IsExpectedType() bool       { return p.Kind == PosExpectedType }
func (p *ConstraintPosition) IsReceiver() bool           { return p.Kind == PosReceiver }

// FixVariable is (this as? FixVariableConstraintPosition<*>)?.variable.
func (p *ConstraintPosition) FixVariable() (sema.TypeVarId, bool) {
	return p.Variable, p.Kind == PosFixVariable
}

// IsArgument: this is ArgumentConstraintPosition<*>.
func (p *ConstraintPosition) IsArgument() bool {
	return p.Kind == PosRegularArgument || p.Kind == PosLambdaArgument
}

func (p ConstraintPosition) String() string {
	switch p.Kind {
	case PosExplicitTypeParameter:
		return fmt.Sprintf("TypeParameter ElementRef(%d)", p.Element)
	case PosInjectedAnotherStubType:
		return fmt.Sprintf("Injected from ElementRef(%d) builder inference call", p.Element)
	case PosBuilderInferenceSubstitution:
		return fmt.Sprintf("Incorporated builder inference constraint %v into ElementRef(%d) call", p.Initial, p.Element)
	case PosExpectedType:
		return "ExpectedType for some call"
	case PosDeclaredUpperBound:
		return "DeclaredUpperBound"
	case PosCallableReference:
		return fmt.Sprintf("Callable reference ElementRef(%d)", p.Element)
	case PosReceiver:
		return fmt.Sprintf("Receiver ElementRef(%d)", p.Element)
	case PosSemiFixVariable, PosFixVariable:
		return "Fix variable " + p.Variable.Data().DebugName.String()
	case PosKnownTypeParameter:
		return "TypeArgument " + sema.RenderType(p.Type)
	case PosRegularArgument:
		return fmt.Sprintf("Argument ElementRef(%d)", p.Element)
	case PosLambdaArgument:
		return "LambdaArgument"
	case PosDelegatedProperty:
		return fmt.Sprintf("Constraint from call ElementRef(%d) for delegated property", p.Element)
	case PosIncorporation:
		return p.Incorporation.String()
	case PosBuilderInference:
		return "For builder inference call"
	case PosProvideDelegateFixation:
		return "ProvideDelegateFixationPosition"
	case PosThrowableUpperBoundAllowingToFixIntoIt:
		return "ThrowableUpperBoundAllowingToFixIntoIt"
	}
	return "SimpleConstraintSystemConstraintPosition"
}

// IncorporationConstraintPosition is IncorporationConstraintPosition (a data class whose
// initialConstraint compares by identity: == compares the pointer).
type IncorporationConstraintPosition struct {
	Initial                *InitialConstraint
	FromDeclaredUpperBound bool
}

// From is the position of the initial constraint.
func (p IncorporationConstraintPosition) From() *ConstraintPosition { return &p.Initial.Position }

func (p IncorporationConstraintPosition) String() string {
	return fmt.Sprintf("Incorporate %v from position %v", p.Initial, p.Initial.Position)
}

// ------------------------------------------------ errors

// CandidateApplicability is CandidateApplicability (declaration order is the upstream
// Comparable order).
type CandidateApplicability uint8

const (
	K1ResolvedToSamWithVararg CandidateApplicability = iota
	Hidden
	K2Unsupported
	InapplicableWrongReceiver
	InapplicableArgumentsMappingError
	Inapplicable
	K2NoCompanionObject
	K1ImpossibleToGenerate
	K1RuntimeError
	K2VisibilityError
	UnsafeCall
	UnstableSmartcast
	ConventionError
	ResolvedLowPriority
	K2NotFunctionAsOperator
	ResolvedNeedPreserveCompatibility
	K2SyntheticResolved
	ResolvedWithError
	Resolved
)

func (a CandidateApplicability) IsSuccess() bool {
	return a >= ResolvedLowPriority && a != ResolvedWithError
}

func (a CandidateApplicability) ShouldStopResolve() bool { return a >= K2SyntheticResolved }

// ErrorKind is the ConstraintSystemError subclass used by K2.
type ErrorKind uint8

const (
	// ErrNewConstraintError (LowerType, UpperType, Position).
	ErrNewConstraintError ErrorKind = iota
	ErrNewConstraintWarning
	// ErrCapturedTypeFromSubtyping (TypeVariable, ConstraintType, Pos).
	ErrCapturedTypeFromSubtyping
	// ErrNotEnoughInformationForTypeParameter (TypeVariable, ResolvedAtom,
	// CouldBeResolvedWithUnrestrictedBuilderInference).
	ErrNotEnoughInformationForTypeParameter
	ErrInferredIntoDeclaredUpperBounds
	// ErrConstrainingTypeIsError (TypeVariable, ConstraintType, Position).
	ErrConstrainingTypeIsError
	// ErrInferredEmptyIntersection (IsError, IncompatibleTypes, CausingTypes, TypeVariable,
	// EmptyKind).
	ErrInferredEmptyIntersection
	ErrOnlyInputTypesDiagnostic
	// ErrMultiLambdaBuilderInferenceRestriction (Anonymous, TypeParameter).
	ErrMultiLambdaBuilderInferenceRestriction
)

// ConstraintSystemError is a ConstraintSystemError (the fields used depend on Kind).
type ConstraintSystemError struct {
	Kind                                            ErrorKind
	LowerType, UpperType, ConstraintType            sema.TypeId
	Position                                        IncorporationConstraintPosition
	Pos                                             ConstraintPosition
	TypeVariable                                    sema.TypeVarId
	ResolvedAtom                                    ElementRef
	CouldBeResolvedWithUnrestrictedBuilderInference bool
	IsError                                         bool
	IncompatibleTypes, CausingTypes                 []sema.TypeId
	EmptyKind                                       ts.EmptyIntersectionTypeKind
	Anonymous                                       ElementRef
	TypeParameter                                   sema.TypeParamId
}

// Applicability is ConstraintSystemError.applicability.
func (e *ConstraintSystemError) Applicability() CandidateApplicability {
	switch e.Kind {
	case ErrNewConstraintError:
		if e.Position.From().IsReceiver() {
			return InapplicableWrongReceiver
		}
		return Inapplicable
	case ErrNewConstraintWarning, ErrInferredIntoDeclaredUpperBounds:
		return Resolved
	case ErrInferredEmptyIntersection:
		if e.IsError {
			return Inapplicable
		}
		return Resolved
	case ErrMultiLambdaBuilderInferenceRestriction:
		return ResolvedWithError
	}
	return Inapplicable
}

// TransformToWarning is NewConstraintError.transformToWarning() (nil for other errors).
func (e *ConstraintSystemError) TransformToWarning() *ConstraintSystemError {
	if e.Kind != ErrNewConstraintError {
		return nil
	}
	return &ConstraintSystemError{Kind: ErrNewConstraintWarning, LowerType: e.LowerType, UpperType: e.UpperType, Position: e.Position}
}
