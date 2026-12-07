package typesystem

// Port of crates/kestrel_sema/src/typesystem/empty_intersection.rs (EmptyIntersectionTypeChecker.kt
// and EmptyIntersectionTypeKind.kt of the Kotlin project, Apache License 2.0).

import . "github.com/agatan/kestrel/internal/sema"

// EmptyIntersectionTypeKind is EmptyIntersectionTypeKind.
type EmptyIntersectionTypeKind uint8

const (
	EmptyMultipleClasses EmptyIntersectionTypeKind = iota
	EmptyFinalClassAndInterface
)

func (k EmptyIntersectionTypeKind) Description() string {
	if k == EmptyMultipleClasses {
		return "multiple incompatible classes"
	}
	return "final class and interface"
}

func (k EmptyIntersectionTypeKind) IsDefinitelyEmpty() bool { return k == EmptyMultipleClasses }

// IsError is EmptyIntersectionTypeKind.isError(settings) (InferenceUtils.kt).
func (k EmptyIntersectionTypeKind) IsError(c Context) bool {
	return k.IsDefinitelyEmpty() && c.Supports(ForbidInferringTypeVariablesIntoEmptyIntersection)
}

// EmptyIntersectionTypeInfo is EmptyIntersectionTypeInfo.
type EmptyIntersectionTypeInfo struct {
	Kind        EmptyIntersectionTypeKind
	CasingTypes []TypeId
}

// ComputeEmptyIntersectionTypeKind is computeEmptyIntersectionTypeKind(types)
// (EmptyIntersectionTypeChecker.computeEmptyIntersectionEmptiness); nil for none.
func ComputeEmptyIntersectionTypeKind(c Context, types []TypeId) *EmptyIntersectionTypeInfo {
	var possible *EmptyIntersectionTypeInfo
	for i, first := range types {
		if !mayCauseEmptyIntersection(c, first) {
			continue
		}
		var firstSubstituted TypeId
		haveFirst := false
		for _, second := range types[i+1:] {
			if !mayCauseEmptyIntersection(c, second) {
				continue
			}
			secondSubstituted := c.EraseContainingTypeParameters(second)
			if !haveFirst {
				firstSubstituted, haveFirst = c.EraseContainingTypeParameters(first), true
			}
			if !mayCauseEmptyIntersection(c, secondSubstituted) && !mayCauseEmptyIntersection(c, firstSubstituted) {
				continue
			}
			info := computeByHavingCommonSubtype(c, firstSubstituted, secondSubstituted)
			if info == nil {
				continue
			}
			if info.Kind.IsDefinitelyEmpty() {
				return info
			}
			possible = info
		}
	}
	return possible
}

func computeByHavingCommonSubtype(c Context, first, second TypeId) *EmptyIntersectionTypeInfo {
	var expanded []TypeId
	extract := func(t TypeId) {
		if tc := c.TypeConstructor(t); c.IsIntersection(tc) {
			expanded = append(expanded, c.Supertypes(tc)...)
		} else {
			expanded = append(expanded, t)
		}
	}
	extract(first)
	extract(second)
	var state *TypeCheckerState
	var possible *EmptyIntersectionTypeInfo
	for i := range expanded {
		ft := c.WithNullability(expanded[i], false)
		ftc := c.TypeConstructor(ft)
		if !mayCauseEmptyIntersection(c, ft) {
			continue
		}
		for _, s := range expanded[i+1:] {
			st := c.WithNullability(s, false)
			stc := c.TypeConstructor(st)
			if !mayCauseEmptyIntersection(c, st) || c.AreEqualTypeConstructors(ftc, stc) {
				continue
			}
			if state == nil {
				state = c.NewTypeCheckerState(true, true)
			}
			if len(FindCorrespondingSupertypes(state, c.LowerBoundIfFlexible(ft), stc)) > 0 ||
				len(FindCorrespondingSupertypes(state, c.LowerBoundIfFlexible(st), ftc)) > 0 {
				continue
			}
			if !c.IsInterface(ftc) && !c.IsInterface(stc) {
				// Two classes have no common subtype if neither is a subtype of the other.
				return &EmptyIntersectionTypeInfo{EmptyMultipleClasses, []TypeId{ft, st}}
			}
			if c.IsFinalClassConstructor(ftc) || c.IsFinalClassConstructor(stc) {
				// No incompatible supertypes: a common subtype exists only if all are interfaces.
				possible = &EmptyIntersectionTypeInfo{EmptyFinalClassAndInterface, []TypeId{ft, st}}
			}
		}
	}
	return possible
}

func mayCauseEmptyIntersection(c Context, t TypeId) bool {
	if c.IsStubType(c.LowerBoundIfFlexible(t)) || c.IsError(t) {
		return false
	}
	tc := c.TypeConstructor(t)
	if !c.IsClassTypeConstructor(tc) && !c.IsTypeParameterTypeConstructor(tc) {
		return false
	}
	// Two interfaces can be an empty intersection too (Inv<String> & B with B : Inv<Int>).
	return !c.IsAnyConstructor(tc) && !c.IsNothingConstructor(tc)
}
