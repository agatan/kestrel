package inference

// Port of ConstraintSystemCompletionContext.kt and ConstraintSystemCompletionMode.kt via
// crates/kestrel_resolve/src/inference/completion.rs.

import "github.com/agatan/kestrel/internal/sema"

// CompletionMode is ConstraintSystemCompletionMode.
type CompletionMode uint8

const (
	CompletionFull CompletionMode = iota
	CompletionPCLAPostponedCall
	CompletionPartial
	CompletionUntilFirstLambda
)

func (m CompletionMode) AllPostponedAtomsShouldBeAnalyzed() bool {
	return m == CompletionFull || m == CompletionPCLAPostponedCall
}
func (m CompletionMode) ShouldForkPointConstraintsBeResolved() bool {
	return m == CompletionFull || m == CompletionUntilFirstLambda
}
func (m CompletionMode) FixNotInferredTypeVariablesToErrorType() bool { return m == CompletionFull }
func (m CompletionMode) PreventFixingTypeVariablesRelatedToReturnType() bool {
	return m == CompletionPartial
}
func (m CompletionMode) IsUntilFirstLambda() bool { return m == CompletionUntilFirstLambda }

// findPostponedArgumentWithFixedInputTypes is findPostponedArgumentWithFixedInputTypes.
func (s *System) findPostponedArgumentWithFixedInputTypes(args []FunctionLikeAtom) FunctionLikeAtom {
next:
	for _, a := range args {
		for _, it := range a.InputTypes() {
			if !s.ContainsOnlyFixedVariables(it) {
				continue next
			}
		}
		return a
	}
	return nil
}

func (s *System) hasLambdaToAnalyze(args []FunctionLikeAtom) bool {
	return s.findPostponedArgumentWithFixedInputTypes(args) != nil
}

func findPostponedArgumentWithRevisableExpectedType(args []PostponedAtom) RevisableAtom {
	for _, a := range args {
		if r, ok := a.(RevisableAtom); ok {
			return r
		}
	}
	return nil
}

func findRemainingNotAnalyzedPostponedArgument[A PostponedAtom](args []A) (A, bool) {
	for _, a := range args {
		if !a.Analyzed() {
			return a, true
		}
	}
	var zero A
	return zero, false
}

// ExtractUpperTypesToCheckIntersectionEmptiness is ExtractUpperTypesToCheckIntersectionEmptiness.
func (s *System) ExtractUpperTypesToCheckIntersectionEmptiness(constraints []*Constraint) []sema.TypeId {
	c := s.Ctx()
	var out []sema.TypeId
	for _, x := range constraints {
		if x.Kind == Upper && !c.Contains(x.Type, func(it sema.TypeId) bool {
			tc := c.TypeConstructor(it)
			return !c.IsClassTypeConstructor(tc) && !c.IsTypeParameterTypeConstructor(tc)
		}) {
			out = append(out, x.Type)
		}
	}
	return out
}
