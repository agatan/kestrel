package typesystem

// Port of crates/kestrel_sema/src/typesystem/strict_equality.rs
// (AbstractStrictEqualityTypeChecker.kt of the Kotlin project, Apache License 2.0).

import . "github.com/agatan/kestrel/internal/sema"

// StrictEqualTypes is AbstractStrictEqualityTypeChecker.strictEqualTypes: String! != String,
// A<String!> != A<String>, A<in Nothing> != A<out Any?>, A<*> != A<out Any?>. Different error
// types are not equal even when errorTypeEqualToAnything is set.
func StrictEqualTypes(c Context, a, b TypeId) bool {
	if a == b {
		return true
	}
	sa, oka := c.AsRigidType(a)
	sb, okb := c.AsRigidType(b)
	if oka && okb {
		return strictEqualRigidTypes(c, sa, sb)
	}
	la, ua, fa := FlexibleBounds(a)
	lb, ub, fb := FlexibleBounds(b)
	if fa && fb {
		return strictEqualRigidTypes(c, la, lb) && strictEqualRigidTypes(c, ua, ub)
	}
	return false
}

func strictEqualRigidTypes(c Context, a, b TypeId) bool {
	_, dnnA := c.AsDefinitelyNotNullType(a)
	_, dnnB := c.AsDefinitelyNotNullType(b)
	if c.ArgumentsCount(a) != c.ArgumentsCount(b) || c.IsMarkedNullable(a) != c.IsMarkedNullable(b) || dnnA != dnnB ||
		!c.AreEqualTypeConstructors(c.TypeConstructorRigid(a), c.TypeConstructorRigid(b)) {
		return false
	}
	if c.IdenticalArguments(a, b) {
		return true
	}
	for i := range c.ArgumentsCount(a) {
		x, y := c.GetArgument(a, i), c.GetArgument(b, i)
		switch {
		case x.Kind == ProjStar && y.Kind == ProjStar:
		case x.Kind != ProjStar && y.Kind != ProjStar:
			if c.ProjectionVariance(x) != c.ProjectionVariance(y) || !StrictEqualTypes(c, x.Type, y.Type) {
				return false
			}
		default:
			return false
		}
	}
	return true
}
