package inference

import (
	"strconv"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// Features are the language features consulted by the inference, resolved once per session.
type Features struct {
	// UseMaxTypeDepthFromInitialConstraints is !DisableMaxTypeDepthFromInitialConstraints.
	UseMaxTypeDepthFromInitialConstraints                 bool
	InferenceEnhancementsIn21                             bool
	StricterConstraintIncorporationRecursionDetector      bool
	ForkIsNotSuccessfulWhenNoBranchIsSuccessful           bool
	ConsiderForkPointsWhenCheckingContradictions          bool
	ImprovedCapturedTypeApproximationInInference          bool
	PCLAEnhancementsIn21                                  bool
	AllowEmptyIntersectionsInResultTypeResolver           bool
	FixationEnhancementsIn22                              bool
	InferenceEnhancementsIn23                             bool
	DiscriminateNothingAsNullabilityConstraintInInference bool
	ReportUpperBoundViolatedInCallArgumentInteractions    bool
	LexicographicVariableReadinessCalculation             bool
	EnhancementsOfSecondIncorporationKind25               bool
	CallCompletionRefinementsFor25                        bool
	EagerLambdaAnalysis                                   bool
}

func featuresOf(c ts.Context) Features {
	s := c.Supports
	return Features{
		UseMaxTypeDepthFromInitialConstraints:                 !s(ts.DisableMaxTypeDepthFromInitialConstraints),
		InferenceEnhancementsIn21:                             s(ts.InferenceEnhancementsIn21),
		StricterConstraintIncorporationRecursionDetector:      s(ts.StricterConstraintIncorporationRecursionDetector),
		ForkIsNotSuccessfulWhenNoBranchIsSuccessful:           s(ts.ForkIsNotSuccessfulWhenNoBranchIsSuccessful),
		ConsiderForkPointsWhenCheckingContradictions:          s(ts.ConsiderForkPointsWhenCheckingContradictions),
		ImprovedCapturedTypeApproximationInInference:          s(ts.ImprovedCapturedTypeApproximationInInference),
		PCLAEnhancementsIn21:                                  s(ts.PCLAEnhancementsIn21),
		AllowEmptyIntersectionsInResultTypeResolver:           s(ts.AllowEmptyIntersectionsInResultTypeResolver),
		FixationEnhancementsIn22:                              s(ts.FixationEnhancementsIn22),
		InferenceEnhancementsIn23:                             s(ts.InferenceEnhancementsIn23),
		DiscriminateNothingAsNullabilityConstraintInInference: s(ts.DiscriminateNothingAsNullabilityConstraintInInference),
		ReportUpperBoundViolatedInCallArgumentInteractions:    s(ts.ReportUpperBoundViolatedInCallArgumentInteractions),
		LexicographicVariableReadinessCalculation:             s(ts.LexicographicVariableReadinessCalculation),
		EnhancementsOfSecondIncorporationKind25:               s(ts.EnhancementsOfSecondIncorporationKind25),
		CallCompletionRefinementsFor25:                        s(ts.CallCompletionRefinementsFor25),
		EagerLambdaAnalysis:                                   s(ts.EagerLambdaAnalysis),
	}
}

// PostponedArgumentInputTypesResolver.TYPE_VARIABLE_NAME_*.
const (
	TypeVariableNamePrefixForLambdaParameterType = "_RP"
	TypeVariableNameForLambdaReturnType          = "_R"
	TypeVariableNamePrefixForCRParameterType     = "_QP"
	TypeVariableNameForCRReturnType              = "_Q"
)

// shouldBeFlexible is TypeVariableMarker.shouldBeFlexible(): the original type parameter has a
// flexible bound.
func shouldBeFlexible(c ts.Context, v sema.TypeVarId) bool {
	p := v.Data().OriginalTypeParameter
	if p == 0 {
		return false
	}
	for _, b := range c.GetUpperBounds(p) {
		if c.IsFlexible(b) {
			return true
		}
	}
	return false
}

// hasOnlyInputTypesAttribute is TypeVariableMarker.hasOnlyInputTypesAttribute().
func hasOnlyInputTypesAttribute(v sema.TypeVarId) bool {
	d := v.Data()
	if d.Kind != sema.TypeVarTypeParameterBased || d.OriginalTypeParameter == 0 {
		return false
	}
	as, _ := d.OriginalTypeParameter.Data().Annotations.Get()
	onlyInputTypes := sema.StandardClassIDs().Annotations.OnlyInputTypes
	for _, a := range as {
		if a.ClassId == onlyInputTypes {
			return true
		}
	}
	return false
}

// isReified is TypeVariableMarker.isReified().
func isReified(v sema.TypeVarId) bool {
	d := v.Data()
	return d.Kind == sema.TypeVarTypeParameterBased && d.OriginalTypeParameter != 0 && d.OriginalTypeParameter.Data().IsReified
}

func NewTypeVariable(name string, original sema.TypeParamId, kind sema.TypeVarKind) sema.TypeVarId {
	return sema.AllocTypeVar(sema.NewName(name), original, kind)
}

// NewTypeParameterBasedTypeVariable is ConeTypeParameterBasedTypeVariable(typeParameterSymbol).
func NewTypeParameterBasedTypeVariable(p sema.TypeParamId) sema.TypeVarId {
	return NewTypeVariable(p.Name().String(), p, sema.TypeVarTypeParameterBased)
}

// NewTypeVariableForLambdaReturnType is ConeTypeVariableForLambdaReturnType(argument, name).
func NewTypeVariableForLambdaReturnType(name string) sema.TypeVarId {
	return NewTypeVariable(name, 0, sema.TypeVarLambdaReturnType)
}

// createTypeVariableForLambdaReturnType is createTypeVariableForLambdaReturnType().
func createTypeVariableForLambdaReturnType() sema.TypeVarId {
	return NewTypeVariable(TypeVariableNameForLambdaReturnType, 0, sema.TypeVarPostponedAtom)
}

func createTypeVariableForLambdaParameterType(index int) sema.TypeVarId {
	return NewTypeVariable(TypeVariableNamePrefixForLambdaParameterType+strconv.Itoa(index), 0, sema.TypeVarLambdaParameterType)
}

func createTypeVariableForCallableReferenceParameterType(index int) sema.TypeVarId {
	return NewTypeVariable(TypeVariableNamePrefixForCRParameterType+strconv.Itoa(index), 0, sema.TypeVarPostponedAtom)
}

// createTypeVariableForCallableReferenceReturnType (upstream reuses the lambda name).
func createTypeVariableForCallableReferenceReturnType() sema.TypeVarId {
	return NewTypeVariable(TypeVariableNameForLambdaReturnType, 0, sema.TypeVarPostponedAtom)
}

// Components are InferenceComponents: the session-wide inference components (the upstream
// component objects are stateless apart from these settings, so they are functions here).
type Components struct {
	Ctx ts.Context
	// Approximator is session.typeApproximator.
	Approximator *ts.Approximator
	Features     Features
}

func NewComponents(c ts.Context, approximator *ts.Approximator) *Components {
	return &Components{Ctx: c, Approximator: approximator, Features: featuresOf(c)}
}

// NewSystem is createConstraintSystem(), allocated in a (nil: the heap).
func (c *Components) NewSystem(a *Arena) *System { return newSystem(c, a) }

// comparisonVariables are the variables of ComparisonTypeVariable by type parameter.
var comparisonVariables sync.Map // sema.TypeParamId → sema.TypeVarId

// ComparisonTypeVariable is the ConeTypeParameterBasedTypeVariable registered for a type
// parameter by the throwaway systems of signature specificity comparisons
// (ConeSimpleConstraintSystemImpl.registerTypeVariables). Upstream creates a fresh variable for
// each comparison; those systems never outlive the comparison and only answer whether a
// contradiction occurred, so one variable per type parameter is equivalent, and the types
// substituted with it are interned once instead of for every comparison.
func ComparisonTypeVariable(p sema.TypeParamId) sema.TypeVarId {
	if v, ok := comparisonVariables.Load(p); ok {
		return v.(sema.TypeVarId)
	}
	v, _ := comparisonVariables.LoadOrStore(p, NewTypeParameterBasedTypeVariable(p))
	return v.(sema.TypeVarId)
}
