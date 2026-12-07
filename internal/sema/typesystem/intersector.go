package typesystem

// Port of crates/kestrel_sema/src/typesystem/intersector.rs (ConeTypeIntersector.kt and
// ConeIntegerLiteralIntersector.kt of the Kotlin project, Apache License 2.0).

import . "github.com/agatan/kestrel/internal/sema"

// IntersectTypes is ConeTypeIntersector.intersectTypes(context, types,
// upperBoundForApproximation) (0: none).
func IntersectTypes(c Context, types []TypeId, upperBoundForApproximation TypeId) TypeId {
	switch len(types) {
	case 0:
		panic("Expected some types")
	case 1:
		return types[0]
	}
	var input []TypeId
	for _, t := range types {
		if d := t.Value(); d.Kind == KIntersection {
			input = append(input, d.Types()...)
		} else {
			input = append(input, t)
		}
	}
	// Raw & dynamic types are not intersected as flexible ones (KT-55762).
	anyFlexible, anyRawOrDynamic := false, false
	for _, t := range input {
		_, _, f := FlexibleBounds(t)
		anyFlexible = anyFlexible || f
		anyRawOrDynamic = anyRawOrDynamic || IsRaw(t) || IsDynamic(t)
	}
	if anyFlexible && !anyRawOrDynamic {
		// (A..B) & C = (A & C)..(B & C)
		lowers, uppers := make([]TypeId, len(input)), make([]TypeId, len(input))
		for i, t := range input {
			lowers[i], uppers[i] = t.LowerBoundIfFlexible(), t.UpperBoundIfFlexible()
		}
		lower := IntersectTypes(c, lowers, upperBoundForApproximation)
		upper := IntersectTypes(c, uppers, upperBoundForApproximation)
		// If C is Nothing?, the result is Nothing!; a non-null C makes the code unreachable, so
		// resolution assumes the purely nullable case.
		if IsNothing(lower) {
			return upper
		}
		return c.ConeFlexibleOrSimpleType(lower, upper, false)
	}
	notNullable := false
	for _, t := range input {
		if !c.CanBeNull(t, true) {
			notNullable = true
			break
		}
	}
	// mapTo(LinkedHashSet())
	var list []TypeId
	for _, t := range input {
		x := t
		if notNullable {
			x = c.MakeConeTypeDefinitelyNotNullOrNotNull(t, false, false)
		}
		if !containsType(list, x) {
			list = append(list, x)
		}
	}
	if len(list) == 1 {
		return list[0]
	}
	// Drop A from (A & B) where B <: A, unless they came from different sources.
	list = removeIfNonSingleErrorOrInRelation(c, list, func(candidate, other TypeId) bool { return isStrictSubtypeOf(c, other, candidate) })
	if len(list) == 0 {
		panic("no types left after removing strict supertypes")
	}
	if r, ok := FindCommonIntegerLiteralIntersectionType(list); ok {
		return r
	}
	list = removeIfNonSingleErrorOrInRelation(c, list, func(candidate, other TypeId) bool {
		return EqualTypesCtx(c, candidate, other, true, false)
	})
	if len(list) == 0 {
		panic("no types left after removing equal types")
	}
	if len(list) == 1 {
		return list[0]
	}
	return NewIntersection(list, upperBoundForApproximation)
}

// removeIfNonSingleErrorOrInRelation iterates with removal: later candidates are compared with
// the already filtered list, like the upstream iterator.
func removeIfNonSingleErrorOrInRelation(c Context, list []TypeId, predicate func(candidate, other TypeId) bool) []TypeId {
	checkRecursive := c.Supports(ChangedIntersectionWithRecursiveCapturedType)
	// Captured types with recursive supertypes are skipped: they could recurse forever
	// through isSubtypeOfForSingleClassifierType calling intersectTypes (KT-82633).
	shouldBeSkipped := func(t TypeId) bool {
		if !checkRecursive {
			return false
		}
		simple := UnwrapToSimpleTypeUsingLowerBound(t)
		d := simple.Value()
		if d.Kind != KCaptured || !d.Constructor.HasSupertypes() {
			return false
		}
		for _, st := range d.Constructor.Supertypes() {
			for _, a := range st.TypeArguments() {
				if a.Kind != ProjStar && UnwrapToSimpleTypeUsingLowerBound(UnwrapToSimpleTypeUsingLowerBound(a.Type)) == simple {
					return true
				}
			}
		}
		return false
	}
	for i := 0; i < len(list); {
		candidate := list[i]
		remove := candidate.IsError() && len(list) > 1
		if !remove && !shouldBeSkipped(candidate) {
			for j, other := range list {
				if j != i && !shouldBeSkipped(other) && predicate(candidate, other) {
					remove = true
					break
				}
			}
		}
		if remove {
			list = append(list[:i], list[i+1:]...)
		} else {
			i++
		}
	}
	return list
}

func isStrictSubtypeOf(c Context, t, supertype TypeId) bool {
	return IsSubtypeOfCtx(c, t, supertype, true) && !IsSubtypeOfCtx(c, supertype, t, true)
}
