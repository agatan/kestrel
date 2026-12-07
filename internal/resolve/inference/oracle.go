package inference

import (
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// trivialOracle is TrivialConstraintTypeInferenceOracle.
type trivialOracle struct{ c ts.Context }

// isNotInterestingConstraint: Nothing(?) <: T is not proper, it's fine to resolve postponed
// arguments without fixing T to Nothing(?).
func (o trivialOracle) isNotInterestingConstraint(c *Constraint) bool {
	return c.Kind == Lower && o.c.IsNothingConstructor(o.c.TypeConstructor(c.Type))
}

// isSuitableResultedType: Nothing(?) is discriminated in favor of the supertype.
func (o trivialOracle) isSuitableResultedType(t sema.TypeId) bool {
	return !o.c.IsNothingConstructor(o.c.TypeConstructor(t)) || o.c.IsDynamic(t)
}

// isGeneratedConstraintTrivial is isGeneratedConstraintTrivial(baseConstraint,
// otherConstraint, generatedConstraintType, isSubtype).
func (o trivialOracle) isGeneratedConstraintTrivial(base, other *Constraint, generated sema.TypeId, isSubtype bool) bool {
	c := o.c
	if isSubtype && (c.IsNothingMarker(generated) || c.IsFlexibleNothing(generated)) {
		return true
	}
	if !isSubtype && c.IsNullableAnyMarker(generated) {
		return true
	}
	// If the types of the constraints used to generate the new one already contain Nothing(?),
	// the resulting constraint is not known to be useless.
	isNothing := func(t sema.TypeId) bool { return c.IsNothingConstructor(c.TypeConstructor(t)) }
	if c.Contains(base.Type, isNothing) || c.Contains(other.Type, isNothing) {
		return false
	}
	// Constraints with nullable Nothing are preserved: Nothing? <: T.
	return c.Contains(generated, func(it sema.TypeId) bool {
		return (c.IsNothingMarker(it) || c.IsFlexibleNothing(it)) && !(c.IsRigidType(it) && c.IsNothingConstructor(c.TypeConstructor(it)) && c.IsMarkedNullable(it))
	})
}

// IsSuitableResultedType is TrivialConstraintTypeInferenceOracle.isSuitableResultedType.
func IsSuitableResultedType(x ts.Context, t sema.TypeId) bool {
	return trivialOracle{x}.isSuitableResultedType(t)
}
