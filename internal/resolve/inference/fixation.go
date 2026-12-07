package inference

// Port of VariableFixationFinder.kt (VariableFixationFinder, AbstractVariableReadinessCalculator),
// LegacyVariableReadinessCalculator.kt and VariableReadinessCalculator.kt (lexicographic, 2.4)
// via crates/kestrel_resolve/src/inference/fixation_finder.rs.

import (
	"github.com/agatan/kestrel/internal/sema"
)

// VariableForFixation is VariableFixationFinder.VariableForFixation.
type VariableForFixation struct {
	Variable                         sema.TypeVarId
	hasProperConstraint              bool
	hasDependencyOnOuterTypeVariable bool
}

func (v VariableForFixation) IsReady() bool {
	return v.hasProperConstraint && !v.hasDependencyOnOuterTypeVariable
}

// Readiness is LegacyVariableReadinessCalculator.TypeVariableFixationReadiness (declaration
// order is the priority order: later is better).
type Readiness uint8

const (
	ReadinessForbidden Readiness = iota
	// ReadinessWithoutProperArgumentConstraint: proper constraint from arguments -- not from
	// upper bound for type parameters.
	ReadinessWithoutProperArgumentConstraint
	// ReadinessOuterTypeVariableDependency is PCLA-only.
	ReadinessOuterTypeVariableDependency
	// ReadinessReadyForFixationDeclaredUpperBoundWithSelfTypes (2.2+: only for reified type
	// parameters).
	ReadinessReadyForFixationDeclaredUpperBoundWithSelfTypes
	// ReadinessWithComplexDependency: after 2.2, only non-proper constraints or constraints
	// with ILT.
	ReadinessWithComplexDependency
	ReadinessWithComplexDependencyAndProperNonIlt
	ReadinessWithComplexDependencyAndProperNonIltEquality
	// ReadinessAllConstraintsTrivialOrNonProper: proper trivial constraint from arguments,
	// Nothing <: T.
	ReadinessAllConstraintsTrivialOrNonProper
	ReadinessRelatedToAnyOutputType
	ReadinessFromIncorporationOfDeclaredUpperBound
	// LOWER T >: SomeRegularType is preferred to UPPER T <: SomeRegularType (KT-41934).
	ReadinessReadyForFixationUpper
	ReadinessReadyForFixationLower
	// ReadinessReadyForFixationCapturedUpperBoundWithSelfTypes: 2.2+, self-type based declared
	// upper bounds in particular situations.
	ReadinessReadyForFixationCapturedUpperBoundWithSelfTypes
	ReadinessReadyForFixationReified
)

// FindFirstVariableForFixation is VariableFixationFinder.findFirstVariableForFixation.
func (s *System) FindFirstVariableForFixation(all []sema.TypeVarId, postponed []PostponedAtom, mode CompletionMode, topLevelType sema.TypeId) (VariableForFixation, bool) {
	if len(all) == 0 {
		return VariableForFixation{}, false
	}
	// Type variables related to return types are only prevented from fixation in PARTIAL-like
	// modes.
	var top sema.TypeId
	if mode.PreventFixingTypeVariablesRelatedToReturnType() {
		top = topLevelType
	}
	dp := NewDependencyProvider(s, postponed, top)
	candidate, ok := s.ChooseBestTypeVariableCandidate(all, dp)
	if !ok {
		return VariableForFixation{}, false
	}
	return s.PrepareVariableForFixation(candidate, dp)
}

// TypeVariableHasProperConstraint is VariableFixationFinder.typeVariableHasProperConstraint.
func (s *System) TypeVariableHasProperConstraint(v sema.TypeVarId) bool {
	dp := NewDependencyProvider(s, nil, 0)
	if s.Components.Features.LexicographicVariableReadinessCalculation {
		r := s.lexicographicReadiness(v, dp)
		return r&qAllowed != 0 && r&qHasProperConstraints != 0
	}
	r := s.Readiness(v, dp)
	return r != ReadinessForbidden && r != ReadinessWithoutProperArgumentConstraint
}

// ChooseBestTypeVariableCandidate is chooseBestTypeVariableCandidateWithLogging: maxByOrNull
// (the first maximum wins).
func (s *System) ChooseBestTypeVariableCandidate(all []sema.TypeVarId, dp *DependencyProvider) (sema.TypeVarId, bool) {
	var best sema.TypeVarId
	found := false
	if s.Components.Features.LexicographicVariableReadinessCalculation {
		var br uint32
		for _, v := range all {
			if r := s.lexicographicReadiness(v, dp); !found || r > br {
				best, br, found = v, r, true
			}
		}
		return best, found
	}
	var br Readiness
	for _, v := range all {
		if r := s.Readiness(v, dp); !found || r > br {
			best, br, found = v, r, true
		}
	}
	return best, found
}

// PrepareVariableForFixation is LegacyVariableReadinessCalculator.prepareVariableForFixation.
func (s *System) PrepareVariableForFixation(candidate sema.TypeVarId, dp *DependencyProvider) (VariableForFixation, bool) {
	if s.Components.Features.LexicographicVariableReadinessCalculation {
		r := s.lexicographicReadiness(candidate, dp)
		if r&qAllowed == 0 {
			return VariableForFixation{}, false
		}
		return VariableForFixation{candidate, r&qHasProperConstraints != 0, r&qHasNoOuterTypeVariableDependency == 0}, true
	}
	switch s.Readiness(candidate, dp) {
	case ReadinessForbidden:
		return VariableForFixation{}, false
	case ReadinessWithoutProperArgumentConstraint:
		return VariableForFixation{candidate, false, false}, true
	case ReadinessOuterTypeVariableDependency:
		return VariableForFixation{candidate, true, true}, true
	}
	return VariableForFixation{candidate, true, false}, true
}

// Readiness is LegacyVariableReadinessCalculator.getReadiness(dependencyProvider).
func (s *System) Readiness(v sema.TypeVarId, dp *DependencyProvider) Readiness {
	if !s.storage.NotFixed.Has(v) || dp.IsVariableRelatedToTopLevelType(v) || s.hasUnprocessedConstraintsInForks(v) ||
		dp.IsRelatedToAtomWithExpectedTypeAsStaticReceiver(v) {
		return ReadinessForbidden
	}
	// Self-type-based cases have no proper constraints but are assumed to be fixed (pre-2.2).
	// 2.2+: self-type-based upper bounds are captured upper bounds (with another constraint
	// like T <: K available, KT-80577); reified variables keep the old behavior.
	if s.areAllProperConstraintsSelfTypeBased(v) {
		if s.Components.Features.FixationEnhancementsIn22 && !s.isReifiedNotFixed(v) && s.hasDirectConstraintToNotFixedRelevantVariable(v) {
			return ReadinessReadyForFixationCapturedUpperBoundWithSelfTypes
		}
		return ReadinessReadyForFixationDeclaredUpperBoundWithSelfTypes
	}
	// Prevents from fixation.
	if !s.hasProperArgumentConstraints(v) {
		return ReadinessWithoutProperArgumentConstraint
	}
	// PCLA only.
	if dp.IsRelatedToOuterTypeVariable(v) {
		return ReadinessOuterTypeVariableDependency
	}
	// The cases below only define the priority order.
	if s.hasDependencyToOtherTypeVariables(v) {
		eq, proper := s.iltConstraintsRelatedFlags(v)
		switch {
		case eq:
			return ReadinessWithComplexDependencyAndProperNonIltEquality
		case proper:
			return ReadinessWithComplexDependencyAndProperNonIlt
		}
		return ReadinessWithComplexDependency
	}
	// TODO: Consider removing this kind of readiness, see KT-63032
	if s.allConstraintsTrivialOrNonProper(v) {
		return ReadinessAllConstraintsTrivialOrNonProper
	}
	if dp.IsVariableRelatedToAnyOutputType(v) {
		return ReadinessRelatedToAnyOutputType
	}
	if s.hasOnlyIncorporatedConstraintsFromDeclaredUpperBound(v, false) {
		return ReadinessFromIncorporationOfDeclaredUpperBound
	}
	if s.isReifiedNotFixed(v) {
		return ReadinessReadyForFixationReified
	}
	// 1.5+ (questionable) logic: LOWER constraints are preferred to UPPER constraints (KT-41934).
	if s.hasLowerNonNothingProperConstraint(v) {
		return ReadinessReadyForFixationLower
	}
	return ReadinessReadyForFixationUpper
}

// constraintsOfNotFixed are the simplified constraints of a not fixed variable (nil when
// fixed); readiness computations do not mutate the system.
func (s *System) constraintsOfNotFixed(v sema.TypeVarId) ([]*Constraint, bool) {
	vwc, ok := s.storage.NotFixed.Get(v)
	if !ok {
		return nil, false
	}
	return vwc.Constraints().Items, true
}

func (s *System) hasLowerNonNothingProperConstraint(v sema.TypeVarId) bool {
	c := s.Ctx()
	cs, _ := s.constraintsOfNotFixed(v)
	for _, it := range cs {
		if it.Kind == Lower && s.isProperArgumentConstraint(it) && !c.IsNothingConstructor(c.TypeConstructor(it.Type)) {
			return true
		}
	}
	return false
}

// hasOnlyIncorporatedConstraintsFromDeclaredUpperBound: the legacy version (ignoreTrivial
// false) and the lexicographic one (trivial constraints ignored).
func (s *System) hasOnlyIncorporatedConstraintsFromDeclaredUpperBound(v sema.TypeVarId, ignoreTrivial bool) bool {
	cs, ok := s.constraintsOfNotFixed(v)
	if !ok {
		return false
	}
	c := s.Ctx()
	for _, it := range cs {
		if !s.isProperArgumentConstraint(it) {
			continue
		}
		if ignoreTrivial && ((it.Kind == Lower && c.IsNothingMarker(it.Type)) || (it.Kind == Upper && c.IsNullableAnyMarker(it.Type))) {
			continue
		}
		if !it.Position.FromDeclaredUpperBound {
			return false
		}
	}
	return true
}

// ------------------------------------------------------------------ AbstractVariableReadinessCalculator

func (s *System) hasDirectConstraintToNotFixedRelevantVariable(v sema.TypeVarId) bool {
	cs, _ := s.constraintsOfNotFixed(v)
	for _, it := range cs {
		if s.isNotFixedRelevantVariable(it.Type) {
			return true
		}
	}
	return false
}

func (s *System) hasUnprocessedConstraintsInForks(v sema.TypeVarId) bool {
	c := s.Ctx()
	for _, e := range s.storage.ConstraintsFromAllForkPoints {
		for _, branch := range e.Data {
			for _, vc := range branch {
				if vc.Var == v || containsTypeVariable(c, vc.Constraint.Type, v) {
					return true
				}
			}
		}
	}
	return false
}

func (s *System) allConstraintsTrivialOrNonProper(v sema.TypeVarId) bool {
	cs, ok := s.constraintsOfNotFixed(v)
	if !ok {
		return false
	}
	o := trivialOracle{s.Ctx()}
	for _, it := range cs {
		if !o.isNotInterestingConstraint(it) && s.isProperArgumentConstraint(it) {
			return false
		}
	}
	return true
}

func (s *System) hasDependencyToOtherTypeVariables(v sema.TypeVarId) bool {
	cs, _ := s.constraintsOfNotFixed(v)
	for _, it := range cs {
		if s.hasDependencyToOtherTypeVariable(it, v) {
			return true
		}
	}
	return false
}

func (s *System) hasDependencyToOtherTypeVariable(constraint *Constraint, owner sema.TypeVarId) bool {
	c := s.Ctx()
	return c.ArgumentsCount(c.LowerBoundIfFlexible(constraint.Type)) != 0 && c.Contains(constraint.Type, func(it sema.TypeId) bool {
		x, ok := asTypeVariable(c.NonClassTypeConstructor(it))
		return ok && x != owner && s.storage.NotFixed.Has(x)
	})
}

// iltConstraintsRelatedFlags is computeIltConstraintsRelatedFlags(): (hasProperNonIltEqualityConstraint,
// hasProperNonIltConstraint).
func (s *System) iltConstraintsRelatedFlags(v sema.TypeVarId) (bool, bool) {
	cs, ok := s.constraintsOfNotFixed(v)
	if !ok || !s.Components.Features.FixationEnhancementsIn22 {
		return false, false
	}
	c := s.Ctx()
	eq, proper := false, false
	for _, it := range cs {
		properNonIlt := s.isProperArgumentConstraint(it) &&
			!c.Contains(it.Type, func(x sema.TypeId) bool { return c.IsIntegerLiteralTypeConstructor(c.NonClassTypeConstructor(x)) })
		eq = eq || (properNonIlt && it.Kind == Equality)
		proper = proper || properNonIlt
	}
	return eq, proper
}

func (s *System) hasProperArgumentConstraints(v sema.TypeVarId) bool {
	c := s.Ctx()
	cs, ok := s.constraintsOfNotFixed(v)
	if !ok {
		return false
	}
	var proper []*Constraint
	for _, it := range cs {
		if s.isProperArgumentConstraint(it) {
			proper = append(proper, it)
		}
	}
	if len(proper) == 0 {
		return false
	}
	// Temporary hack to fail calls which contain callable references resolved though OI with
	// uninferred type parameters.
	for _, x := range cs {
		if c.Contains(x.Type, c.IsUninferredParameter) {
			return false
		}
	}
	// Only relevant to semi-fixation of input types for OverloadResolutionByLambdaReturnType.
	if !s.allowSemiFixationToOtherTypeVariables {
		return true
	}
	for _, it := range proper {
		if it.Kind != Lower {
			return true
		}
	}
	// All proper constraints are LOWER: the common supertype is undefined when all of them are
	// type variables and there are more than one.
	if len(proper) <= 1 {
		return true
	}
	for _, it := range proper {
		if x, ok := asTypeVariable(c.TypeConstructor(it.Type)); !ok || !s.storage.NotFixed.Has(x) {
			return true
		}
	}
	return false
}

// isProperArgumentConstraint is Constraint.isProperArgumentConstraint().
func (s *System) isProperArgumentConstraint(constraint *Constraint) bool {
	return s.isProperTypeFF(constraint.Type) && !constraint.Position.Initial.Position.IsDeclaredUpperBound() &&
		!constraint.IsNullabilityConstraint && !constraint.IsNoInfer
}

func (s *System) isProperTypeFF(t sema.TypeId) bool {
	c := s.Ctx()
	return isProperTypeForFixation(c, t, s.allowSemiFixationToOtherTypeVariables, s.storage.NotFixed.Has, func(x sema.TypeId) bool {
		return !c.Contains(x, s.isNotFixedRelevantVariable)
	})
}

func (s *System) isNotFixedRelevantVariable(t sema.TypeId) bool {
	key, ok := asTypeVariable(s.Ctx().NonClassTypeConstructor(t))
	if !ok || !s.storage.NotFixed.Has(key) {
		return false
	}
	if s.countedProperActive {
		if _, ok := s.typeVariablesCountedProper[key]; ok {
			return false
		}
	}
	return true
}

func (s *System) isReifiedNotFixed(v sema.TypeVarId) bool {
	return s.storage.NotFixed.Has(v) && isReified(v)
}

func (s *System) isProperSelfTypeConstraint(constraint *Constraint, owner sema.TypeVarId) bool {
	c := s.Ctx()
	tc := c.TypeConstructor(constraint.Type)
	return constraint.Position.From().IsDeclaredUpperBound() &&
		(hasRecursiveTypeParametersWithGivenSelfType(c, tc) || isRecursiveTypeParameter(c, tc)) &&
		!s.hasDependencyToOtherTypeVariable(constraint, owner)
}

func (s *System) areAllProperConstraintsSelfTypeBased(v sema.TypeVarId) bool {
	cs, ok := s.constraintsOfNotFixed(v)
	if !ok || len(cs) == 0 {
		return false
	}
	selfType, otherProper := false, false
	for _, it := range cs {
		if s.isProperSelfTypeConstraint(it, v) {
			selfType = true
		}
		if s.isProperArgumentConstraint(it) {
			otherProper = true
		}
		if selfType && otherProper {
			break
		}
	}
	return selfType && !otherProper
}

// ------------------------------------------------------------------ VariableReadinessCalculator

// q is the TypeVariableFixationReadinessQuality mask 1 shl (30 - ordinal): readiness values
// compare as integers (the lexicographic order of the qualities).
func q(ordinal uint) uint32 { return 1 << (30 - ordinal) }

var (
	qAllowed                                                           = q(0)
	qHasProperConstraints                                              = q(1)
	qHasNoOuterTypeVariableDependency                                  = q(2)
	qHasCapturedUpperBoundWithSelfTypes                                = q(3)
	qHasProperNonSelfTypeBasedConstraint                               = q(4)
	qHasNoDependenciesToOtherVariables                                 = q(5)
	qHasProperNonTrivialConstraints                                    = q(6)
	qHasProperNonTrivialConstraintsOtherThanIncorporatedFromDeclaredUB = q(7)
	qReified                                                           = q(8)
	qHasProperFlexibleLowerConstraint                                  = q(9)
	qHasProperNonIltConstraint                                         = q(10)
	qHasNoExplicitLowerNothingConstraint                               = q(11)
	qHasProperEqualityConstraint                                       = q(12)
	qHasProperNonNothingNonUpperConstraint                             = q(13)
)

// lexicographicReadiness is VariableReadinessCalculator.getReadiness(dependencyProvider) as a
// bit mask.
func (s *System) lexicographicReadiness(v sema.TypeVarId, dp *DependencyProvider) uint32 {
	if !s.storage.NotFixed.Has(v) || dp.IsVariableRelatedToTopLevelType(v) || s.hasUnprocessedConstraintsInForks(v) ||
		dp.IsRelatedToAtomWithExpectedTypeAsStaticReceiver(v) {
		return 0
	}
	c := s.Ctx()
	selfTypeBased := s.areAllProperConstraintsSelfTypeBased(v)
	r := qAllowed
	set := func(m uint32, b bool) {
		if b {
			r |= m
		}
	}
	hasProper := s.hasProperArgumentConstraints(v) || selfTypeBased
	set(qHasProperConstraints, hasProper)
	set(qHasNoOuterTypeVariableDependency, !dp.IsRelatedToOuterTypeVariable(v))
	set(qHasCapturedUpperBoundWithSelfTypes, selfTypeBased && s.Components.Features.FixationEnhancementsIn22 && !s.isReifiedNotFixed(v) &&
		s.hasDirectConstraintToNotFixedRelevantVariable(v))
	set(qHasProperNonSelfTypeBasedConstraint, hasProper && !selfTypeBased)
	set(qHasNoDependenciesToOtherVariables, !s.hasDependencyToOtherTypeVariables(v))
	set(qHasProperNonTrivialConstraints, !s.allConstraintsTrivialOrNonProper(v))
	set(qHasProperNonTrivialConstraintsOtherThanIncorporatedFromDeclaredUB, !s.hasOnlyIncorporatedConstraintsFromDeclaredUpperBound(v, true))
	cs, _ := s.constraintsOfNotFixed(v)
	flexibleLower, lowerNothing, properEquality, properNonNothingNonUpper := false, false, false, false
	for _, it := range cs {
		proper := s.isProperArgumentConstraint(it)
		nothing := c.IsNothingConstructor(c.TypeConstructor(it.Type))
		flexibleLower = flexibleLower || (it.Kind == Lower && proper && c.IsFlexible(it.Type))
		lowerNothing = lowerNothing || (it.Kind == Lower && nothing)
		properEquality = properEquality || (it.Kind == Equality && proper)
		properNonNothingNonUpper = properNonNothingNonUpper || (it.Kind != Upper && proper && !nothing)
	}
	set(qHasProperFlexibleLowerConstraint, flexibleLower)
	_, properNonIlt := s.iltConstraintsRelatedFlags(v)
	set(qReified, s.isReifiedNotFixed(v))
	set(qHasProperNonIltConstraint, properNonIlt)
	set(qHasNoExplicitLowerNothingConstraint, !lowerNothing)
	set(qHasProperEqualityConstraint, properEquality)
	set(qHasProperNonNothingNonUpperConstraint, properNonNothingNonUpper)
	return r
}
