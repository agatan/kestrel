package inference

// Port of ResultTypeResolver.kt and TypeVariableDirectionCalculator.ResolveDirection via
// crates/kestrel_resolve/src/inference/result_type_resolver.rs. The variable is passed by id: the
// transactions run in between (isEqualityConstraintCompatible) may add and roll back
// constraints, and the constraints are re-read afterwards, as upstream reads the same mutable
// object.

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ResolveDirection is TypeVariableDirectionCalculator.ResolveDirection.
type ResolveDirection uint8

const (
	ToSubtype ResolveDirection = iota
	ToSupertype
	UnknownDirection
)

var internalTypesApproximation = ts.Conf{Kind: ts.ConfInternalTypesApproximation}

// constraintsOf are the simplified constraints of a not fixed variable, re-read on each call
// (the loops over them are read-only; transactions run between them).
func (s *System) constraintsOf(v sema.TypeVarId) []*Constraint {
	vwc, ok := s.storage.NotFixed.Get(v)
	if !ok {
		panic("inference: not fixed type variable expected: " + v.Data().DebugName.String())
	}
	return vwc.Constraints().Items
}

// FindResultType is findResultType(variableWithConstraints, direction).
func (s *System) FindResultType(v sema.TypeVarId, direction ResolveDirection) sema.TypeId {
	if r, ok := s.FindResultTypeOrNull(v, direction); ok {
		return r
	}
	// No proper constraints: getDefaultType(direction, constraints).
	if self, ok := s.defaultTypeForSelfType(v, s.constraintsOf(v)); ok {
		return self
	}
	if direction == ToSubtype {
		return s.Ctx().NothingType()
	}
	return s.Ctx().NullableAnyType()
}

func (s *System) approximateToSuperTypeOrSelf(t, superTypeCandidate sema.TypeId) sema.TypeId {
	c := s.Ctx()
	a := s.Components.Approximator
	// An ILT subtype is approximated using the upper type as the expected type.
	if c.IsIntegerLiteralTypeConstructor(c.TypeConstructor(t)) {
		if r, ok := a.ApproximateToSuperTypeInInference(t, ts.Conf{Kind: ts.ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType,
			ExpectedTypeForILT: superTypeCandidate}); ok {
			return r
		}
		return t
	}
	if r, ok := a.ApproximateToSuperTypeInInference(t, internalTypesApproximation); ok {
		return r
	}
	return t
}

func (s *System) approximateToSubTypeOrSelf(t sema.TypeId) sema.TypeId {
	if r, ok := s.Components.Approximator.ApproximateToSubTypeInInference(t, internalTypesApproximation); ok {
		return r
	}
	return t
}

// FindResultTypeOrNull is findResultTypeOrNull(variableWithConstraints, direction).
func (s *System) FindResultTypeOrNull(v sema.TypeVarId, direction ResolveDirection) (sema.TypeId, bool) {
	c := s.Ctx()
	fromEqual, hasEqual := s.FindResultIfThereIsEqualsConstraint(v, false)
	if hasEqual && s.isAppropriateResultTypeFromEqualityConstraints(fromEqual) {
		return fromEqual, true
	}
	sub, hasSub := s.findSubType(v)
	super, hasSuper := s.findSuperType(v)
	var preparedSub, preparedSuper sema.TypeId
	if s.Components.Features.ImprovedCapturedTypeApproximationInInference {
		preparedSub, preparedSuper = s.prepareSubAndSuperTypes(v, sub, hasSub, super, hasSuper)
	} else {
		preparedSub, preparedSuper = s.prepareSubAndSuperTypesLegacy(v, sub, hasSub, super, hasSuper)
	}
	var fromDirection sema.TypeId
	if direction == ToSubtype || direction == UnknownDirection {
		fromDirection = s.resultType(v, preparedSub, preparedSuper)
	} else {
		fromDirection = s.resultType(v, preparedSuper, preparedSub)
	}
	// Generally two types: one from an EQUAL constraint, which must be ILT-based, and one from
	// the UPPER/LOWER constraints.
	switch {
	case !hasEqual:
		return fromDirection, fromDirection != 0
	case fromDirection == 0:
		return fromEqual, true
	case !c.IsNothingConstructor(c.TypeConstructor(fromDirection)) && ts.IsSubtypeOfCtx(c, fromDirection, fromEqual, true):
		return fromDirection, true
	}
	return fromEqual, true
}

// isAppropriateResultTypeFromEqualityConstraints: K2 does not fix to a result type from EQ
// constraints containing ILTs.
func (s *System) isAppropriateResultTypeFromEqualityConstraints(t sema.TypeId) bool {
	c := s.Ctx()
	return !c.Contains(t, func(x sema.TypeId) bool { return c.IsIntegerLiteralConstantTypeConstructor(c.TypeConstructor(x)) })
}

// prepareSubAndSuperTypes: ILTs and captured types are always approximated unless this leads
// to a contradiction (e.g. A<C> <: T <: A<C> with C = Captured(*)). 0 is none.
func (s *System) prepareSubAndSuperTypes(v sema.TypeVarId, sub sema.TypeId, hasSub bool, super sema.TypeId, hasSuper bool) (sema.TypeId, sema.TypeId) {
	c := s.Ctx()
	var preparedSub, preparedSuper sema.TypeId
	if hasSub {
		a := s.approximateToSuperTypeOrSelf(sub, super)
		preparedSub = a
		if s.shouldBeUsedWithoutApproximation(sub, a, v) {
			preparedSub = sub
		}
	}
	if hasSuper {
		a := s.approximateToSubTypeOrSelf(super)
		preparedSuper = a
		if s.shouldBeUsedWithoutApproximation(super, a, v) || hasRecursiveTypeParametersWithGivenSelfType(c, c.TypeConstructor(super)) {
			preparedSuper = super
		}
	}
	// The super type should be the most flexible, the sub type the least one.
	return preparedSub, s.makeFlexibleIfNecessary(v, preparedSuper)
}

// shouldBeUsedWithoutApproximation: whether using approximated as the result type leads to a
// contradiction (false when nothing was approximated).
func (s *System) shouldBeUsedWithoutApproximation(resultType, approximated sema.TypeId, v sema.TypeVarId) bool {
	if resultType == approximated || s.HasContradiction() {
		return false
	}
	c := s.Ctx()
	// TODO(related to KT-64802) upstream: this check shouldn't be necessary
	if c.IsIntegerLiteralTypeConstructor(c.TypeConstructor(resultType)) {
		return false
	}
	return !s.IsEqualityConstraintCompatible(approximated, c.TypeVariableDefaultType(v))
}

func (s *System) prepareSubAndSuperTypesLegacy(v sema.TypeVarId, sub sema.TypeId, hasSub bool, super sema.TypeId, hasSuper bool) (sema.TypeId, sema.TypeId) {
	c := s.Ctx()
	a := s.Components.Approximator
	similar := hasSub && hasSuper && s.similarOrCloselyBoundCapturedTypes(sub, super)
	var preparedSub, preparedSuper sema.TypeId
	if hasSub {
		preparedSub = sub
		if !similar {
			if r, ok := a.ApproximateToSuperTypeInInference(sub, internalTypesApproximation); ok {
				preparedSub = r
			}
		}
	}
	if hasSuper {
		preparedSuper = super
		if !similar && !hasRecursiveTypeParametersWithGivenSelfType(c, c.TypeConstructor(super)) {
			if r, ok := a.ApproximateToSubTypeInInference(super, internalTypesApproximation); ok {
				preparedSuper = r
			}
		}
	}
	return preparedSub, s.makeFlexibleIfNecessary(v, preparedSuper)
}

func (s *System) similarOrCloselyBoundCapturedTypes(sub, super sema.TypeId) bool {
	c := s.Ctx()
	lc := c.TypeConstructor(c.LowerBoundIfFlexible(sub))
	if !c.IsCapturedTypeConstructor(lc) {
		return false
	}
	if slices.Contains(c.Supertypes(lc), super) && c.Contains(super, func(it sema.TypeId) bool { return c.IsCapturedTypeConstructor(c.TypeConstructor(it)) }) {
		return true
	}
	return lc == c.TypeConstructor(c.UpperBoundIfFlexible(sub)) && lc == c.TypeConstructor(c.LowerBoundIfFlexible(super)) &&
		lc == c.TypeConstructor(c.UpperBoundIfFlexible(super))
}

// makeFlexibleIfNecessary propagates nullness flexibility from type variables in other
// constraints into the result type (UPPER(T..T?), UPPER(Foo?) => Foo!).
func (s *System) makeFlexibleIfNecessary(v sema.TypeVarId, t sema.TypeId) sema.TypeId {
	if t == 0 {
		return 0
	}
	c := s.Ctx()
	if !c.IsRigidType(t) {
		return t
	}
	for _, it := range s.constraintsOf(v) {
		if c.TypeConstructor(it.Type).Kind == ts.TCTypeVariable && c.HasFlexibleNullability(it.Type) {
			return c.CreateTrivialFlexibleTypeOrSelf(c.MakeDefinitelyNotNullOrNotNull(t, false))
		}
	}
	return t
}

func (s *System) resultType(v sema.TypeVarId, first, second sema.TypeId) sema.TypeId {
	if first == 0 || second == 0 {
		if first != 0 {
			return first
		}
		return second
	}
	if r, ok := s.specialResultForIntersectionType(first, second); ok {
		return r
	}
	if s.isSuitableType(first, v) {
		return first
	}
	if s.isSuitableType(second, v) {
		return second
	}
	return first
}

func (s *System) specialResultForIntersectionType(first, second sema.TypeId) (sema.TypeId, bool) {
	c := s.Ctx()
	if c.IsIntersection(c.TypeConstructor(first)) && !ts.IsSubtypeOfCtx(c, s.toPublicType(first), s.toPublicType(second), true) {
		return c.CreateTypeWithUpperBoundForIntersectionResult(first, second), true
	}
	return 0, false
}

func (s *System) toPublicType(t sema.TypeId) sema.TypeId {
	if r, ok := s.Components.Approximator.ApproximateToSuperTypeInInference(t, ts.SaveAnonymousTypes); ok {
		return r
	}
	return t
}

func (s *System) isSuitableType(resultType sema.TypeId, v sema.TypeVarId) bool {
	c := s.Ctx()
	var filtered []*Constraint
	for _, it := range s.constraintsOf(v) {
		if s.isProperConstraint(it) {
			filtered = append(filtered, it)
		}
	}
	// TODO(KT-68213) upstream: only used for checking of incompatible ILT approximations in K1
	for _, it := range filtered {
		if !CheckConstraint(c, it.Type, it.Kind, resultType) {
			return false
		}
	}
	if (trivialOracle{c}).isSuitableResultedType(resultType) {
		return true
	}
	// Nothing and Nothing? are not allowed for reified parameters.
	if isReified(v) {
		return false
	}
	if !c.IsNullableType(resultType) {
		return s.mayNothingBeConsideredAsSuitableResultType(filtered)
	}
	// K2: allUpperConstraintsAreFromBounds
	for _, it := range filtered {
		if it.Kind == Upper && !it.Position.FromDeclaredUpperBound && !it.Position.From().IsDeclaredUpperBound() {
			return false
		}
	}
	return true
}

func (s *System) mayNothingBeConsideredAsSuitableResultType(constraints []*Constraint) bool {
	if !s.Components.Features.DiscriminateNothingAsNullabilityConstraintInInference {
		// It's ok to fix the result to non-nullable Nothing when the parameter is not reified
		// (2.3 and earlier).
		return true
	}
	// Nothing <: T can't be used to infer T = Nothing in case it's a nullability constraint
	// (KT-81948).
	var lower []*Constraint
	for _, it := range constraints {
		if it.Kind == Lower {
			lower = append(lower, it)
		}
	}
	return !(len(lower) == 1 && lower[0].IsNullabilityConstraint)
}

func (s *System) findSubType(v sema.TypeVarId) (sema.TypeId, bool) {
	c := s.Ctx()
	lower := s.prepareLowerConstraints(v)
	if len(lower) == 0 {
		return 0, false
	}
	// CST for a set of type variables is not defined.
	if len(lower) > 1 && !slices.ContainsFunc(lower, func(it sema.TypeId) bool {
		return !c.IsStubTypeForVariableInSubtypingOrCaptured(ts.UnwrapToSimpleTypeUsingLowerBound(it))
	}) {
		// Only allowed when semi-fixing for input types for OverloadResolutionByLambdaReturnType.
		if !s.allowSemiFixationToOtherTypeVariables {
			panic("inference: only type-variable built constraints found for " + v.Data().DebugName.String())
		}
		return 0, false
	}
	types := s.sinkIntegerLiteralTypes(lower)
	cst := ts.CommonSuperType(c, types)
	containsStub := func(t sema.TypeId) bool {
		return c.Contains(t, func(it sema.TypeId) bool {
			r, ok := c.AsRigidType(it)
			return ok && c.IsStubTypeForVariableInSubtyping(r)
		})
	}
	if containsStub(cst) {
		var withoutStubs []sema.TypeId
		for _, t := range types {
			if !containsStub(t) {
				withoutStubs = append(withoutStubs, t)
			}
		}
		if len(withoutStubs) != 0 {
			cst = ts.CommonSuperType(c, withoutStubs)
		} else if s.storage.OuterSystemVariablesPrefixSize > 0 {
			// Only possible for PCLA: local stub types become the corresponding type variables.
			cst = ts.SubstituteOrSelf(ts.StubTypesToTypeVariablesSubstitutor, c, cst)
		}
	}
	return cst, true
}

func (s *System) prepareLowerConstraints(v sema.TypeVarId) []sema.TypeId {
	c := s.Ctx()
	atLeastOneProper, atLeastOneNonProper := false, false
	var lower []sema.TypeId
	for _, constraint := range s.constraintsOf(v) {
		if constraint.Kind != Lower || constraint.IsNoInfer {
			continue
		}
		lower = append(lower, constraint.Type)
		if s.isProperTypeForFixationRTR(constraint.Type) {
			atLeastOneProper = true
		} else {
			atLeastOneNonProper = true
		}
	}
	if !atLeastOneProper {
		return nil
	}
	// PCLA slow path: TV fixation is only allowed for nested PCLA calls.
	if s.storage.OuterSystemVariablesPrefixSize > 0 {
		sub := s.BuildNotFixedVariablesToStubTypesSubstitutor()
		for i, t := range lower {
			lower[i] = ts.SubstituteOrSelf(sub, c, t)
		}
		return lower
	}
	if !atLeastOneNonProper {
		return lower
	}
	sub := s.BuildNotFixedVariablesToStubTypesSubstitutor()
	for i, t := range lower {
		if !s.isProperTypeForFixationRTR(t) {
			lower[i] = ts.SubstituteOrSelf(sub, c, t)
		}
	}
	return lower
}

func (s *System) sinkIntegerLiteralTypes(types []sema.TypeId) []sema.TypeId {
	c := s.Ctx()
	key := func(t sema.TypeId) int {
		if c.Contains(t, func(it sema.TypeId) bool {
			r, ok := c.AsRigidType(it)
			return ok && c.IsIntegerLiteralType(r)
		}) {
			return 1
		}
		return 0
	}
	slices.SortStableFunc(types, func(a, b sema.TypeId) int { return key(a) - key(b) })
	return types
}

func (s *System) computeUpperType(upper []*Constraint) sema.TypeId {
	c := s.Ctx()
	types := make([]sema.TypeId, len(upper))
	for i, it := range upper {
		types[i] = it.Type
	}
	intersection := c.IntersectTypes(types)
	if s.Components.Features.AllowEmptyIntersectionsInResultTypeResolver {
		return intersection
	}
	tc := c.TypeConstructor(intersection)
	unwanted := false
	if c.IsIntersection(tc) {
		classes, finals := 0, false
		for _, it := range c.Supertypes(tc) {
			x := c.TypeConstructor(it)
			if c.IsClassTypeConstructor(x) && !c.IsInterface(x) {
				classes++
			}
			if c.IsCommonFinalClassConstructor(x) {
				finals = true
			}
		}
		unwanted = classes > 1 || finals
	}
	if !unwanted {
		return intersection
	}
	// No intersection type is inferred if there is an explicit expected type.
	var filtered []sema.TypeId
	for _, it := range upper {
		if !it.IsExpectedTypePosition() {
			filtered = append(filtered, it.Type)
		}
	}
	if len(filtered) != 0 {
		return c.IntersectTypes(filtered)
	}
	return intersection
}

func (s *System) findSuperType(v sema.TypeVarId) (sema.TypeId, bool) {
	c := s.Ctx()
	hasNotNull := false
	var upper []*Constraint
	for _, it := range s.constraintsOf(v) {
		if it.Kind != Upper {
			continue
		}
		if s.isProperConstraint(it) {
			upper = append(upper, it)
			continue
		}
		// Non-proper constraints like recursive upper bounds can still contribute nullability.
		if !c.IsNullableType(it.Type) {
			hasNotNull = true
		}
	}
	if len(upper) == 0 {
		return 0, false
	}
	it := s.computeUpperType(upper)
	if hasNotNull && c.IsNullableType(it) && s.Components.Features.InferenceEnhancementsIn23 {
		return c.MakeDefinitelyNotNullOrNotNull(it, false), true
	}
	return it, true
}

// defaultTypeForSelfType is getDefaultTypeForSelfType(constraints).
func (s *System) defaultTypeForSelfType(v sema.TypeVarId, constraints []*Constraint) (sema.TypeId, bool) {
	c := s.Ctx()
	p := c.TypeVariableTypeParameter(v)
	if p == 0 {
		return 0, false
	}
	var recursive []sema.TypeId
	for _, constraint := range constraints {
		if !constraint.Position.From().IsDeclaredUpperBound() {
			continue
		}
		if t, ok := extractTypeForGivenRecursiveTypeParameter(c, constraint.Type, p); ok {
			recursive = append(recursive, t)
		}
	}
	if len(recursive) == 0 {
		return 0, false
	}
	star := c.CreateStarProjection()
	super := s.prepareSupertypeForCaptured(v, recursive, func(sema.Projection) sema.Projection { return star })
	return c.CreateCapturedType(star, []sema.TypeId{super}, 0, sema.CaptureFromExpression), true
}

func (s *System) prepareSupertypeForCaptured(v sema.TypeVarId, types []sema.TypeId, mapTypeVariable func(sema.Projection) sema.Projection) sema.TypeId {
	c := s.Ctx()
	mapped := make([]sema.TypeId, len(types))
	for i, t := range types {
		mapped[i] = c.ReplaceArgumentsDeeply(t, func(it sema.Projection) sema.Projection {
			pt, ok := it.TypeOrNone()
			if !ok {
				return it
			}
			tc := c.TypeConstructor(pt)
			if x, ok := asTypeVariable(tc); ok {
				if x == v {
					return mapTypeVariable(it)
				}
				// Only self-recursion with a single type variable is supported: the others
				// become uninferred types.
				return c.CreateTypeArgument(c.CreateUninferredType(tc), c.ProjectionVariance(it))
			}
			return it
		})
	}
	return c.IntersectTypes(mapped)
}

func (s *System) isProperConstraint(c *Constraint) bool {
	return s.isProperTypeForFixationRTR(c.Type) && !c.IsNoInfer
}

// isProperTypeForFixationRTR is KotlinTypeMarker.isProperTypeForFixation() of the
// ResultTypeResolver (c.isProperType).
func (s *System) isProperTypeForFixationRTR(t sema.TypeId) bool {
	return isProperTypeForFixation(s.Ctx(), t, s.allowSemiFixationToOtherTypeVariables, s.storage.NotFixed.Has, s.IsProperType)
}

// FindResultIfThereIsEqualsConstraint is findResultIfThereIsEqualsConstraint(variableWithConstraints,
// isStrictMode).
func (s *System) FindResultIfThereIsEqualsConstraint(v sema.TypeVarId, strict bool) (sema.TypeId, bool) {
	var proper []*Constraint
	for _, it := range s.constraintsOf(v) {
		if it.Kind == Equality && s.isProperConstraint(it) {
			proper = append(proper, it)
		}
	}
	return s.representativeFromEqualityConstraints(v, proper, strict)
}

// representativeFromEqualityConstraints discriminates integer literal types as they are less
// specific than separate integer types.
func (s *System) representativeFromEqualityConstraints(v sema.TypeVarId, proper []*Constraint, strict bool) (sema.TypeId, bool) {
	if len(proper) == 0 {
		return 0, false
	}
	c := s.Ctx()
	types := make([]sema.TypeId, len(proper))
	for i, it := range proper {
		types[i] = it.Type
	}
	var nonLiteral []sema.TypeId
	for _, t := range types {
		var literal bool
		if strict {
			literal = c.Contains(t, func(it sema.TypeId) bool { return c.IsIntegerLiteralTypeConstructor(c.TypeConstructor(it)) })
		} else {
			literal = c.IsIntegerLiteralTypeConstructor(c.TypeConstructor(t))
		}
		if !literal {
			nonLiteral = append(nonLiteral, t)
		}
	}
	if r, ok := c.SingleBestRepresentative(nonLiteral); ok {
		return r, true
	}
	if strict {
		return 0, false
	}
	if r, ok := c.SingleBestRepresentative(types); ok {
		return r, true
	}
	// A contradiction: the variable is best fixed to exactly the type argument the user has
	// provided for it (ReportUpperBoundViolatedInCallArgumentInteractions). Without the feature
	// upstream returns the fallback type with a TypeWillChangeAttribute (warning only, not
	// modeled).
	if s.Components.Features.ReportUpperBoundViolatedInCallArgumentInteractions {
		defaultType := c.TypeVariableDefaultType(v)
		for _, it := range proper {
			if it.Position.From().Kind == PosExplicitTypeParameter && it.Position.Initial.A == defaultType {
				return it.Type, true
			}
		}
	}
	return types[0], true
}
