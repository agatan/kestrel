package typesystem

// Port of crates/kestrel_sema/src/typesystem/type_utils.rs (compiler/fir/semantics.api
// .../TypeUtils.kt, compiler/fir/cones .../ConeTypeUtils.kt, ConeBuiltinTypeUtils.kt and
// .../resolve/TypeExpansionUtils.kt of the Kotlin project, Apache License 2.0).
//
// Representation notes (see sema/types.go):
//   - A flexible type's attributes are its lower bound's (a flexible type stores none).
//   - ConeRawType is a flexible type whose lower bound has the AttrRaw attribute.
//   - isTrivial is not stored: a flexible type is trivial iff its upper bound is
//     lower.withNullability(true), which is how toTrivialFlexibleType builds it.

import (
	. "github.com/agatan/kestrel/internal/sema"
)

// StandardTypes is StandardTypes (fir/tree Primitives.kt).
type StandardTypes struct {
	Boolean, Char, Byte, Short, Int, Long, Float, Double TypeId
	Any, NullableAny, Nothing, NullableNothing, Unit     TypeId
	String, UByte, UShort, UInt, ULong                   TypeId
}

var standardTypes = func() *StandardTypes {
	ids := StandardClassIDs()
	t := func(c ClassId, n bool) TypeId { return ClassType(c, nil, n) }
	return &StandardTypes{
		Boolean: t(ids.Boolean, false), Char: t(ids.Char, false), Byte: t(ids.Byte, false), Short: t(ids.Short, false),
		Int: t(ids.Int, false), Long: t(ids.Long, false), Float: t(ids.Float, false), Double: t(ids.Double, false),
		Any: t(ids.Any, false), NullableAny: t(ids.Any, true), Nothing: t(ids.Nothing, false), NullableNothing: t(ids.Nothing, true),
		Unit: t(ids.Unit, false), String: t(ids.String, false), UByte: t(ids.UByte, false), UShort: t(ids.UShort, false),
		UInt: t(ids.UInt, false), ULong: t(ids.ULong, false),
	}
}()

func Standard() *StandardTypes { return standardTypes }

// ------------------------------------------------------------------ structural helpers

// FlexibleBounds are the bounds of a ConeFlexibleType (including ConeDynamicType).
func FlexibleBounds(t TypeId) (lower, upper TypeId, ok bool) {
	if t.Tag() != TypeIdTagGlobal {
		return 0, 0, false // flexible types are untagged
	}
	d := t.Data()
	if d.Kind == KFlexible || d.Kind == KDynamic {
		return d.Lower, d.Upper, true
	}
	return 0, 0, false
}

func IsDynamic(t TypeId) bool { return t.Kind() == KDynamic }

// IsClassLike is `this is ConeClassLikeType` (class and error types).
func IsClassLike(t TypeId) bool { k := t.Kind(); return k == KClass || k == KError }

// IsLookupTagBased is `this is ConeLookupTagBasedType`.
func IsLookupTagBased(t TypeId) bool {
	k := t.Kind()
	return k == KClass || k == KError || k == KTypeParameter
}

// IsSimple is `this is ConeSimpleKotlinType` (not flexible, not DNN).
func IsSimple(t TypeId) bool {
	k := t.Kind()
	return k != KFlexible && k != KDynamic && k != KDefinitelyNotNull
}

func IsRaw(t TypeId) bool { return t.LowerBoundIfFlexible().Attrs().Flags&AttrRaw != 0 }

// IsRawFlexible is `this is ConeRawType`.
func IsRawFlexible(t TypeId) bool { return t.Kind() == KFlexible && IsRaw(t) }

// IsTrivialFlexible is ConeFlexibleType.isTrivial (see the file comment).
func IsTrivialFlexible(t TypeId) bool {
	if t.Kind() != KFlexible {
		return false
	}
	return trivialFlexible.Get(t, isTrivialFlexible)
}

// trivialFlexible memoizes isTrivialFlexible, which interns the nullable variants of the lower
// bound to compare them.
var trivialFlexible TypeBoolMemo

func isTrivialFlexible(t TypeId) bool {
	d := t.Value()
	lower, upper := d.Lower, d.Upper
	lk := lower.Kind()
	return !IsRaw(t) && !lower.IsMarkedNullable() && lk != KIntersection && lk != KDefinitelyNotNull &&
		(upper == withNullabilitySimple(lower, true, false) || upper == withNullabilitySimple(lower, true, true))
}

// Attributes is ConeKotlinType.attributes (shared slices; do not modify).
func Attributes(t TypeId) Attrs {
	if t.IsDirect() {
		return Attrs{}
	}
	d := t.Data()
	switch d.Kind {
	case KFlexible, KDynamic, KDefinitelyNotNull:
		return Attributes(d.Lower)
	case KIntersection:
		acc := Attributes(d.Types()[0])
		for _, x := range d.Types()[1:] {
			acc = IntersectAttrs(&acc, ptr(Attributes(x)))
		}
		return acc
	case KIntegerLiteral:
		return Attrs{}
	}
	return *d.Attrs()
}

func ptr[T any](v T) *T { return &v }

// IsMarkedNullable is the cone extension (no type alias expansion).
func IsMarkedNullable(t TypeId) bool {
	if t.IsDirect() {
		return t.IsMarkedNullable()
	}
	d := t.Data()
	switch d.Kind {
	case KFlexible, KDynamic:
		return IsMarkedNullable(d.Lower) && IsMarkedNullable(d.Upper)
	case KDefinitelyNotNull:
		return false
	case KIntersection:
		for _, x := range d.Types() {
			if !IsMarkedNullable(x) {
				return false
			}
		}
		return true
	}
	return t.IsMarkedNullable()
}

func IsMarkedOrFlexiblyNullable(t TypeId) bool {
	if _, u, ok := FlexibleBounds(t); ok {
		return IsMarkedNullable(u)
	}
	return IsMarkedNullable(t)
}

func HasFlexibleMarkedNullability(t TypeId) bool {
	if l, u, ok := FlexibleBounds(t); ok {
		return IsMarkedNullable(l) != IsMarkedNullable(u)
	}
	return false
}

// ClassIdOfType is ConeKotlinType.classId (0 when not a class type).
func ClassIdOfType(t TypeId) ClassId {
	if d := t.LowerBoundIfFlexible().Value(); d.Kind == KClass {
		return d.Class
	}
	return 0
}

func UnwrapLowerBound(t TypeId) TypeId {
	d := t.Value()
	switch d.Kind {
	case KDefinitelyNotNull, KFlexible, KDynamic:
		return UnwrapLowerBound(d.Lower)
	}
	return t
}

func UnwrapToSimpleTypeUsingLowerBound(t TypeId) TypeId {
	l := t.LowerBoundIfFlexible()
	if d := l.Value(); d.Kind == KDefinitelyNotNull {
		return d.Lower
	}
	return l
}

func isBuiltinType(t TypeId, class ClassId, nullable bool) bool {
	if t.IsDirect() {
		return false
	}
	d := t.Data()
	return d.Kind == KClass && d.Class == class && d.Nullable == nullable
}

func IsAny(t TypeId) bool             { return isBuiltinType(t, StandardClassIDs().Any, false) }
func IsNullableAny(t TypeId) bool     { return isBuiltinType(t, StandardClassIDs().Any, true) }
func IsNothing(t TypeId) bool         { return isBuiltinType(t, StandardClassIDs().Nothing, false) }
func IsNullableNothing(t TypeId) bool { return isBuiltinType(t, StandardClassIDs().Nothing, true) }
func IsUnit(t TypeId) bool            { return isBuiltinType(t, StandardClassIDs().Unit, false) }

// IsPrimitive: a primitive class type not marked nullable.
func IsPrimitive(t TypeId) bool {
	d := t.Value()
	return d.Kind == KClass && StandardClassIDs().IsPrimitiveType(d.Class) && !d.Nullable
}

func IsUnsignedTypeOrNullableUnsignedType(t TypeId) bool {
	d := t.Value()
	return d.Kind == KClass && StandardClassIDs().IsUnsignedType(d.Class)
}

func IsPrimitiveNumberOrUnsignedNumberType(t TypeId) bool {
	d := t.Value()
	ids := StandardClassIDs()
	return d.Kind == KClass && (ids.IsPrimitiveNumberType(d.Class) || ids.IsPrimitiveUnsignedNumberType(d.Class))
}

func HasEnhancedNullability(t TypeId) bool { return Attributes(t).Flags&AttrEnhancedNullability != 0 }

// ------------------------------------------------------------------ construction helpers

// NewIntersection is the delicate ConeIntersectionType constructor.
func NewIntersection(types []TypeId, upperBoundForApproximation TypeId) TypeId {
	return IntersectionType(types, upperBoundForApproximation)
}

// IntersectionWithUpperBound is ConeIntersectionType.withUpperBound.
func IntersectionWithUpperBound(t TypeId, upper TypeId) TypeId {
	d := t.Value()
	if d.Kind != KIntersection {
		panic("IntersectionWithUpperBound on " + RenderType(t))
	}
	return NewIntersection(d.Types(), upper)
}

// IntersectionMapTypes is ConeIntersectionType.mapTypes.
func IntersectionMapTypes(t TypeId, f func(TypeId) TypeId) TypeId {
	d := t.Value()
	if d.Kind != KIntersection {
		panic("IntersectionMapTypes on " + RenderType(t))
	}
	types := make([]TypeId, len(d.Types()))
	for i, x := range d.Types() {
		types[i] = f(x)
	}
	ub := d.Upper
	if ub != 0 {
		ub = f(ub)
	}
	return NewIntersection(types, ub)
}

// NewFlexible is ConeFlexibleType(lower, upper) without the bound equality check.
func NewFlexible(lower, upper TypeId) TypeId { return FlexibleType(lower, upper) }

// NewRaw is ConeRawType.create(lower, upper).
func NewRaw(lower, upper TypeId) TypeId {
	if !IsClassLike(lower) || !IsClassLike(upper) {
		panic("Raw bounds are expected to be class-like types, but " + RenderType(lower) + " and " + RenderType(upper) + " were found")
	}
	if lower.Attrs().Flags&AttrRaw == 0 {
		a := *lower.Attrs()
		a.Flags |= AttrRaw
		lower = lower.WithAttrs(&a)
	}
	return FlexibleType(lower, upper)
}

// ReplaceProjectionType is replaceType / wrapProjection.
func ReplaceProjectionType(p Projection, t TypeId) Projection {
	if p.Kind == ProjStar {
		return p
	}
	return Projection{Kind: p.Kind, Type: t}
}

func withNullabilitySimple(t TypeId, nullable, preserveAttributes bool) TypeId {
	return withNullabilitySimpleAttrs(t, nullable, t.Attrs(), preserveAttributes)
}

func computeNullabilityAttrs(a *Attrs, nullable, preserveAttributes bool) Attrs {
	if preserveAttributes {
		return *a
	}
	// .remove(EnhancedNullability).remove(ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute)
	without := RemoveFlags(a, AttrEnhancedNullability)
	without = RemoveExplicitTypeArgument(&without)
	if r, ok := TransformTypesWith(&without, func(x TypeId) (TypeId, bool) { return withNullabilitySimple(x, nullable, false), true }); ok {
		return r
	}
	return without
}

func withNullabilitySimpleAttrs(t TypeId, nullable bool, a *Attrs, preserveAttributes bool) TypeId {
	attrs := computeNullabilityAttrs(a, nullable, preserveAttributes)
	dv := t.Value()
	d := &dv
	if IsMarkedNullable(t) == nullable && d.Attrs().Equal(&attrs) {
		return t
	}
	n := d.Spec()
	switch d.Kind {
	case KClass, KTypeParameter, KCaptured, KTypeVariable:
		n.Nullable = nullable
	case KStub:
		// ConeStubTypeForTypeVariableInSubtyping(constructor, nullable): no attributes.
		return StubType(d.Var, nullable, d.ForSubtyping)
	case KIntegerLiteral:
		// ConeIntegerLiteral*TypeImpl(..., nullable): attributes are always empty.
		return IntegerLiteralType(d.Lit, nullable)
	case KError:
		n.ErrNullable = BoolFalse
		if nullable {
			n.ErrNullable = BoolTrue
		}
	default:
		panic("withNullabilitySimple on " + RenderType(t))
	}
	n.Attrs = &attrs
	return Intern(n)
}

func projectionsEqual(a, b []Projection) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// WithArguments is ConeKotlinType.withArguments(arguments).
func WithArguments(t TypeId, arguments []Projection) TypeId {
	if projectionsEqual(t.TypeArguments(), arguments) {
		return t
	}
	d := t.Value()
	switch d.Kind {
	case KClass:
		n := d.Spec()
		n.Args = arguments
		return Intern(n)
	case KDefinitelyNotNull:
		return DefinitelyNotNullType(WithArguments(d.Lower, arguments))
	case KFlexible:
		if IsRaw(t) {
			return NewRaw(WithArguments(d.Lower, arguments), WithArguments(d.Upper, arguments))
		}
		return NewFlexible(WithArguments(d.Lower, arguments), WithArguments(d.Upper, arguments))
	case KError:
		// ConeErrorType keeps its identity; our error types carry no arguments.
		return t
	}
	panic("Not supported: WithArguments on " + RenderType(t))
}

// WithArgumentsBy is ConeKotlinType.withArguments { replacement }.
func WithArgumentsBy(t TypeId, replacement func(Projection) Projection) TypeId {
	args := t.TypeArguments()
	if len(args) == 0 {
		return t
	}
	n := make([]Projection, len(args))
	for i, a := range args {
		n[i] = replacement(a)
	}
	return WithArguments(t, n)
}

// WithAttributes is ConeKotlinType.withAttributes(attributes).
func WithAttributes(t TypeId, a Attrs) TypeId {
	own := Attributes(t)
	if own.Equal(&a) {
		return t
	}
	d := t.Value()
	switch d.Kind {
	case KClass, KError, KTypeParameter, KTypeVariable, KCaptured:
		return t.WithAttrs(&a)
	case KDefinitelyNotNull:
		return DefinitelyNotNullType(WithAttributes(d.Lower, a))
	case KFlexible:
		if IsRaw(t) {
			return NewRaw(WithAttributes(d.Lower, a), WithAttributes(d.Upper, a))
		}
		return NewFlexible(WithAttributes(d.Lower, a), WithAttributes(d.Upper, a))
	case KDynamic:
		return DynamicType(WithAttributes(d.Lower, a), WithAttributes(d.Upper, a))
	}
	// TODO upstream: attributes of intersection, stub and ILT types are not applied.
	return t
}

// ConeEquals is ConeKotlinType.equals: structural equality in which only the attributes that
// implement equality upstream take part (@EnhancedNullability, @ParameterName, the explicit
// type argument of a synthetically flexible type).
func ConeEquals(a, b TypeId) bool {
	if a == b {
		return true
	}
	da, db := a.Value(), b.Value()
	equalAttributes := func() bool {
		x, y := da.Attrs(), db.Attrs()
		return x.Flags&AttrEnhancedNullability == y.Flags&AttrEnhancedNullability && x.ParameterName == y.ParameterName &&
			x.ExplicitTypeArgument == y.ExplicitTypeArgument && x.Flags&AttrExplicitTypeArgumentFeature == y.Flags&AttrExplicitTypeArgumentFeature
	}
	if da.Kind != db.Kind {
		return false
	}
	switch da.Kind {
	case KClass:
		if da.Class != db.Class || da.Nullable != db.Nullable || len(da.Args()) != len(db.Args()) || !equalAttributes() {
			return false
		}
		for i := range da.Args() {
			x, y := da.Args()[i], db.Args()[i]
			if x.Kind != y.Kind || (x.Kind != ProjStar && !ConeEquals(x.Type, y.Type)) {
				return false
			}
		}
		return true
	case KTypeParameter:
		return da.Param == db.Param && da.Nullable == db.Nullable && equalAttributes()
	case KTypeVariable:
		return da.Var == db.Var && da.Nullable == db.Nullable && equalAttributes()
	case KFlexible, KDynamic:
		return ConeEquals(da.Lower, db.Lower) && ((IsTrivialFlexible(a) && IsTrivialFlexible(b)) || ConeEquals(da.Upper, db.Upper))
	case KDefinitelyNotNull:
		return ConeEquals(da.Lower, db.Lower)
	case KIntersection:
		if len(da.Types()) != len(db.Types()) {
			return false
		}
		for _, x := range da.Types() {
			found := false
			for _, y := range db.Types() {
				if ConeEquals(x, y) {
					found = true
					break
				}
			}
			if !found {
				return false
			}
		}
		return true
	}
	// Captured, stub, integer literal and error types: identity.
	return false
}

// WithCombinedAttributesFrom is ConeKotlinType.withCombinedAttributesFrom(other).
func WithCombinedAttributesFrom(t, other TypeId) TypeId {
	o := Attributes(other)
	if o.IsEmpty() {
		return t
	}
	return WithAttributes(t, AddAttrs(ptr(Attributes(t)), &o))
}

// Contains is ConeKotlinType.contains(predicate) of ConeTypeUtils.kt (with a visited set).
func Contains(t TypeId, predicate func(TypeId) bool) bool {
	visited := map[TypeId]struct{}{}
	return containsRec(t, predicate, visited)
}

func containsRec(t TypeId, predicate func(TypeId) bool, visited map[TypeId]struct{}) bool {
	if _, ok := visited[t]; ok {
		return false
	}
	if predicate(t) {
		return true
	}
	visited[t] = struct{}{}
	if t.IsDirect() {
		return false
	}
	d := t.Data()
	switch d.Kind {
	case KFlexible, KDynamic:
		return containsRec(d.Lower, predicate, visited) || (!IsTrivialFlexible(t) && containsRec(d.Upper, predicate, visited))
	case KDefinitelyNotNull:
		return containsRec(d.Lower, predicate, visited)
	case KIntersection:
		for _, x := range d.Types() {
			if containsRec(x, predicate, visited) {
				return true
			}
		}
	case KClass:
		for _, a := range d.Args() {
			if a.Kind != ProjStar && containsRec(a.Type, predicate, visited) {
				return true
			}
		}
	}
	return false
}

func HasError(t TypeId) bool { return Contains(t, func(x TypeId) bool { return x.IsError() }) }
func HasCapture(t TypeId) bool {
	return Contains(t, func(x TypeId) bool { return x.Kind() == KCaptured })
}

// ConvertToNonRawVersion is ConeKotlinType.convertToNonRawVersion().
func ConvertToNonRawVersion(t TypeId) TypeId {
	if !IsRaw(t) {
		return t
	}
	a := RemoveFlags(ptr(Attributes(t)), AttrRaw)
	if d := t.Value(); d.Kind == KFlexible {
		return NewFlexible(WithAttributes(d.Lower, a), d.Upper)
	}
	return WithAttributes(t, a)
}

// ReplaceArgumentsWithStarProjections is replaceArgumentsWithStarProjections.
func ReplaceArgumentsWithStarProjections(t TypeId) TypeId {
	n := len(t.TypeArguments())
	if n == 0 {
		return t
	}
	return WithArguments(t, make([]Projection, n))
}

// FullyExpandedType is ConeKotlinType.fullyExpandedType(session).
func (c Context) FullyExpandedType(t TypeId) TypeId {
	switch t.Kind() {
	case KFlexible:
		return c.MapTypesOrSelf(t, true, func(b TypeId) (TypeId, bool) { return c.FullyExpandedType(b), true })
	case KClass:
		if e, ok := c.Env.ExpandTypeAlias(t); ok {
			return e
		}
	}
	return t
}

// WithNullabilityFull is withNullability(nullable, typeContext, attributes, preserveAttributes);
// attrsOverride nil keeps the type's attributes.
func (c Context) WithNullabilityFull(t TypeId, nullable bool, attrsOverride *Attrs, preserveAttributes bool) TypeId {
	own := Attributes(t)
	base := &own
	if attrsOverride != nil {
		base = attrsOverride
	}
	attrs := computeNullabilityAttrs(base, nullable, preserveAttributes)
	if !HasFlexibleMarkedNullability(t) && IsMarkedNullable(t) == nullable && own.Equal(&attrs) && t.LowerBoundIfFlexible().Kind() != KIntersection {
		return t
	}
	dv := t.Value()
	d := &dv
	switch d.Kind {
	case KDynamic:
		return t
	case KFlexible:
		if IsTrivialFlexible(t) {
			return c.WithNullabilityFull(d.Lower, nullable, nil, preserveAttributes)
		}
		return c.ConeFlexibleOrSimpleType(c.WithNullabilityFull(d.Lower, nullable, nil, preserveAttributes),
			c.WithNullabilityFull(d.Upper, nullable, nil, preserveAttributes), false)
	case KIntersection:
		if nullable {
			return IntersectionMapTypes(t, func(x TypeId) TypeId { return c.WithNullabilityFull(x, true, nil, preserveAttributes) })
		}
		for _, x := range d.Types() {
			if !IsMarkedOrFlexiblyNullable(x) {
				return t
			}
		}
		return IntersectionMapTypes(t, func(x TypeId) TypeId { return c.WithNullabilityFull(x, false, nil, preserveAttributes) })
	case KDefinitelyNotNull:
		if nullable {
			return c.WithNullabilityFull(d.Lower, true, nil, preserveAttributes)
		}
		return t
	}
	return withNullabilitySimpleAttrs(t, nullable, base, preserveAttributes)
}

// WithNullability is withNullability(nullable, typeContext).
func (c Context) WithNullability(t TypeId, nullable bool) TypeId {
	return c.WithNullabilityFull(t, nullable, nil, false)
}

// WithNullabilityOf is withNullabilityOf(otherType).
func (c Context) WithNullabilityOf(t, other TypeId) TypeId {
	if HasFlexibleMarkedNullability(t) && HasFlexibleMarkedNullability(other) {
		return t
	}
	return c.WithNullability(t, IsMarkedNullable(other))
}

// WithNullabilityOfCanBeNull is withNullabilityOfCanBeNull(otherType).
func (c Context) WithNullabilityOfCanBeNull(t, other TypeId) TypeId {
	if HasFlexibleMarkedNullability(t) && HasFlexibleMarkedNullability(other) {
		return t
	}
	return c.WithNullability(t, c.CanBeNull(other, true))
}

// ConeFlexibleOrSimpleType is coneFlexibleOrSimpleType(typeContext, lower, upper, isTrivial).
func (c Context) ConeFlexibleOrSimpleType(lower, upper TypeId, isTrivial bool) TypeId {
	if l, _, ok := FlexibleBounds(lower); ok {
		return c.ConeFlexibleOrSimpleType(l, upper, isTrivial)
	}
	if _, u, ok := FlexibleBounds(upper); ok {
		return c.ConeFlexibleOrSimpleType(lower, u, isTrivial)
	}
	equal := lower == upper
	if !isTrivial {
		equal = StrictEqualTypes(c, lower, upper)
	}
	if equal {
		return lower
	}
	return NewFlexible(lower, upper)
}

// ToTrivialFlexibleType is ConeRigidType.toTrivialFlexibleType(typeContext).
func (c Context) ToTrivialFlexibleType(t TypeId) TypeId {
	return NewFlexible(t, c.WithNullability(t, true))
}

// MapTypesOrNull is ConeFlexibleType.mapTypesOrNull(typeContext, dropIdentity, f); f's false is
// null.
func (c Context) MapTypesOrNull(t TypeId, dropIdentity bool, f func(TypeId) (TypeId, bool)) (TypeId, bool) {
	lower, upper, ok := FlexibleBounds(t)
	if !ok {
		panic("MapTypesOrNull on a non-flexible type")
	}
	ml, okl := f(lower)
	if okl && dropIdentity && ml == lower {
		okl = false
	}
	if IsTrivialFlexible(t) {
		if !okl {
			return 0, false
		}
		if _, _, flex := FlexibleBounds(ml); !flex {
			return c.ConeFlexibleOrSimpleType(ml, c.WithNullabilityFull(ml, true, nil, true), true), true
		}
		if a := Attributes(ml); a.IsEmpty() {
			return ml, true
		}
	}
	mu, oku := f(upper)
	if oku && dropIdentity && mu == upper {
		oku = false
	}
	if !okl && !oku {
		return 0, false
	}
	if !IsRawFlexible(t) {
		if !okl {
			ml = lower
		}
		if !oku {
			mu = upper
		}
		return c.ConeFlexibleOrSimpleType(ml, mu, false), true
	}
	rl, ru := lower, upper
	if okl {
		rl = ml.LowerBoundIfFlexible()
	}
	if oku {
		ru = mu.UpperBoundIfFlexible()
	}
	return NewRaw(rl, ru), true
}

// MapTypesOrSelf is ConeFlexibleType.mapTypesOrSelf.
func (c Context) MapTypesOrSelf(t TypeId, dropIdentity bool, f func(TypeId) (TypeId, bool)) TypeId {
	if r, ok := c.MapTypesOrNull(t, dropIdentity, f); ok {
		return r
	}
	return t
}

func (c Context) makesSenseToBeDefinitelyNotNull(t TypeId, avoidComprehensiveCheck bool) bool {
	switch t.Kind() {
	case KTypeParameter:
		return avoidComprehensiveCheck || c.IsNullableType(t)
	case KTypeVariable, KCaptured:
		if avoidComprehensiveCheck {
			return true
		}
		state := c.NewTypeCheckerState(false, false)
		return !IsSubtypeOfAny(state, t)
	}
	return false
}

// CreateDefinitelyNotNull is ConeDefinitelyNotNullType.create(original, typeContext,
// avoidComprehensiveCheck); false when it makes no sense.
func (c Context) CreateDefinitelyNotNull(original TypeId, avoidComprehensiveCheck bool) (TypeId, bool) {
	d := original.Value()
	switch d.Kind {
	case KDefinitelyNotNull:
		return original, true
	case KFlexible, KDynamic:
		return c.CreateDefinitelyNotNull(d.Lower, avoidComprehensiveCheck)
	}
	if c.makesSenseToBeDefinitelyNotNull(original, avoidComprehensiveCheck) {
		return DefinitelyNotNullType(c.WithNullabilityFull(original, false, nil, true)), true
	}
	return 0, false
}

// MakeConeTypeDefinitelyNotNullOrNotNull is
// ConeKotlinType.makeConeTypeDefinitelyNotNullOrNotNull(typeContext, avoidComprehensiveCheck,
// preserveAttributes).
func (c Context) MakeConeTypeDefinitelyNotNullOrNotNull(t TypeId, avoidComprehensiveCheck, preserveAttributes bool) TypeId {
	if expanded := c.FullyExpandedType(t); expanded != t {
		return c.MakeConeTypeDefinitelyNotNullOrNotNull(expanded, avoidComprehensiveCheck, preserveAttributes)
	}
	if t.Kind() == KIntersection {
		r := IntersectionMapTypes(t, func(x TypeId) TypeId {
			return c.MakeConeTypeDefinitelyNotNullOrNotNull(x, avoidComprehensiveCheck, false)
		})
		if !c.Env.SupportsFeature(FixesForIntersectionTypesIn25) {
			return IntersectionWithUpperBound(r, 0)
		}
		return r
	}
	if dnn, ok := c.CreateDefinitelyNotNull(t, avoidComprehensiveCheck); ok {
		return dnn
	}
	return c.WithNullabilityFull(t, false, nil, preserveAttributes)
}

// CanBeNull is ConeKotlinType.canBeNull(session, considerTypeVariableBounds).
func (c Context) CanBeNull(t TypeId, considerTypeVariableBounds bool) bool {
	return c.canBeNullRec(t, considerTypeVariableBounds, map[TypeId]struct{}{})
}

func (c Context) canBeNullRec(t TypeId, consider bool, visited map[TypeId]struct{}) bool {
	if _, ok := visited[t]; ok {
		return false
	}
	visited[t] = struct{}{}
	d := t.Value()
	switch d.Kind {
	case KFlexible, KDynamic:
		return c.canBeNullRec(d.Upper, consider, visited)
	case KDefinitelyNotNull:
		return false
	case KTypeParameter:
		if d.Nullable {
			return true
		}
		for _, b := range c.Env.TypeParameterBounds(d.Param) {
			if !c.canBeNullRec(b, consider, visited) {
				return false
			}
		}
		return true
	case KStub:
		return d.Nullable || c.canBeNullRec(TypeVariableType(d.Var, false), consider, visited)
	case KIntersection:
		for _, x := range d.Types() {
			if !c.canBeNullRec(x, consider, visited) {
				return false
			}
		}
		return true
	case KCaptured:
		if d.Nullable {
			return true
		}
		if !d.Constructor.HasSupertypes() {
			return false
		}
		for _, x := range d.Constructor.Supertypes() {
			if !c.canBeNullRec(x, consider, visited) {
				return false
			}
		}
		return true
	case KError:
		return d.ErrNullable != BoolFalse
	case KClass:
		return d.Nullable || IsMarkedNullable(c.FullyExpandedType(t))
	case KIntegerLiteral:
		return d.Nullable
	case KTypeVariable:
		if d.Nullable {
			return true
		}
		if !consider {
			return false
		}
		p := d.Var.Data().OriginalTypeParameter
		if p == 0 {
			return true
		}
		// allBoundsAreNullableOrUnresolved
		for _, b := range c.Env.TypeParameterBounds(p) {
			if !c.CanBeNull(b, true) {
				return false
			}
		}
		return true
	}
	return false
}

// IsExtensionFunctionTypeCone is ConeKotlinType.isExtensionFunctionType(session).
func (c Context) IsExtensionFunctionTypeCone(t TypeId) bool {
	x := c.FullyExpandedType(UnwrapToSimpleTypeUsingLowerBound(t))
	return Attributes(x).Flags&AttrExtensionFunctionType != 0
}

// IsSubtypeOfTypes is ConeKotlinType.isSubtypeOf(superType, session, errorTypesEqualToAnything).
func (c Context) IsSubtypeOfTypes(sub, sup TypeId, errorTypesEqualToAnything bool) bool {
	if sub == sup {
		return true
	}
	s := acquireState(c, errorTypesEqualToAnything, false, false)
	r := IsSubtypeOf(s, sub, sup)
	releaseState(s)
	return r
}

// EqualTypesWith is ConeKotlinType.equalTypes(otherType, session, errorTypesEqualToAnything).
func (c Context) EqualTypesWith(a, b TypeId, errorTypesEqualToAnything bool) bool {
	if a == b {
		return true
	}
	s := acquireState(c, errorTypesEqualToAnything, false, false)
	r := EqualTypes(s, a, b)
	releaseState(s)
	return r
}
