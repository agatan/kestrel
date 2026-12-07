package inference

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ConstraintKind is ConstraintKind.
type ConstraintKind uint8

const (
	Lower ConstraintKind = iota
	Upper
	Equality
)

var constraintKindNames = [...]string{"Lower", "Upper", "Equality"}

func (k ConstraintKind) String() string { return constraintKindNames[k] }

// ImpliesLower: for EQUALITY, we effectively have both directions.
func (k ConstraintKind) ImpliesLower() bool { return k != Upper }

// ImpliesUpper: for EQUALITY, we effectively have both directions.
func (k ConstraintKind) ImpliesUpper() bool { return k != Lower }

func (k ConstraintKind) Opposite() ConstraintKind {
	switch k {
	case Lower:
		return Upper
	case Upper:
		return Lower
	}
	return Equality
}

// DerivedFrom is Constraint.derivedFrom: the sorted set of type variables which led to the
// creation of a constraint via the second incorporation kind (nil: empty; never mutated).
type DerivedFrom []sema.TypeVarId

func (d DerivedFrom) Contains(v sema.TypeVarId) bool {
	_, ok := slices.BinarySearch(d, v)
	return ok
}

// Union is derivedFrom + other.derivedFrom.
func (d DerivedFrom) Union(o DerivedFrom) DerivedFrom {
	switch {
	case len(d) == 0:
		return o
	case len(o) == 0:
		return d
	}
	v := make(DerivedFrom, 0, len(d)+len(o))
	v = append(append(v, d...), o...)
	slices.Sort(v)
	return slices.Compact(v)
}

// UnionWith is SmartSet.create(a).also { it.addAll(b) }.also { it.add(v) }.
func (d DerivedFrom) UnionWith(o DerivedFrom, x sema.TypeVarId) DerivedFrom {
	v := make(DerivedFrom, 0, len(d)+len(o)+1)
	v = append(append(append(v, d...), o...), x)
	slices.Sort(v)
	return slices.Compact(v)
}

// Constraint is Constraint.
type Constraint struct {
	Kind ConstraintKind
	// Type: flexible types are allowed here.
	Type     sema.TypeId
	Position IncorporationConstraintPosition
	// TypeHashCode stands in for type.hashCode(): the type, except for flexible types, whose
	// bounds have the DNN lower bound unwrapped (T!!..T? and T..T? share it).
	TypeHashCode sema.TypeId
	DerivedFrom  DerivedFrom
	// IsNullabilityConstraint: `Nothing? <: Tv` created during incorporation for `Kv? <: Tv`.
	IsNullabilityConstraint bool
	IsNoInfer               bool
	// InputTypePositionBeforeIncorporation is an OnlyInputTypeConstraintPosition (nil: none).
	InputTypePositionBeforeIncorporation *ConstraintPosition
}

func newConstraint(a *Arena, kind ConstraintKind, t sema.TypeId, position IncorporationConstraintPosition, derivedFrom DerivedFrom, isNullability, isNoInfer bool,
	inputTypePosition *ConstraintPosition) *Constraint {
	c := a.constraint()
	*c = Constraint{Kind: kind, Type: t, Position: position, TypeHashCode: typeHashCode(t), DerivedFrom: derivedFrom,
		IsNullabilityConstraint: isNullability, IsNoInfer: isNoInfer, InputTypePositionBeforeIncorporation: inputTypePosition}
	return c
}

// upstreamEquals is Constraint.equals (type hash, kind, position, type).
func (c *Constraint) upstreamEquals(o *Constraint) bool {
	return c.TypeHashCode == o.TypeHashCode && c.Kind == o.Kind && c.Position == o.Position && c.Type == o.Type
}

// IsExpectedTypePosition is Constraint.isExpectedTypePosition().
func (c *Constraint) IsExpectedTypePosition() bool {
	k := c.Position.From().Kind
	return k == PosExpectedType || k == PosDelegatedProperty
}

func (c *Constraint) String() string {
	return fmt.Sprintf("%v(%s) from %v", c.Kind, sema.RenderType(c.Type), c.Position)
}

func typeHashCode(t sema.TypeId) sema.TypeId {
	if t.Kind() != sema.KFlexible {
		return t
	}
	d := t.Value()
	lower := d.Lower
	if lower.Kind() == sema.KDefinitelyNotNull {
		lower = lower.Value().Lower
	}
	return sema.FlexibleType(lower, d.Upper)
}

// InitialConstraint is InitialConstraint.
type InitialConstraint struct {
	A, B sema.TypeId
	// ConstraintKind: see CheckConstraint.
	ConstraintKind ConstraintKind
	Position       ConstraintPosition
}

func (c *InitialConstraint) AsStringWithoutPosition() string {
	sign := map[ConstraintKind]string{Equality: "==", Lower: ":>", Upper: "<:"}[c.ConstraintKind]
	return sema.RenderType(c.A) + " " + sign + " " + sema.RenderType(c.B)
}

func (c *InitialConstraint) String() string {
	return c.AsStringWithoutPosition() + " from " + c.Position.String()
}

// CheckConstraint is checkConstraint(constraintType, constraintKind, resultType) (fresh type
// checker states).
func CheckConstraint(c ts.Context, constraintType sema.TypeId, kind ConstraintKind, resultType sema.TypeId) bool {
	switch kind {
	case Equality:
		return ts.EqualTypesCtx(c, constraintType, resultType, true, false)
	case Lower:
		return ts.IsSubtypeOfCtx(c, constraintType, resultType, true)
	}
	return ts.IsSubtypeOfCtx(c, resultType, constraintType, true)
}
