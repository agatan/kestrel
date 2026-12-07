package typesystem

import (
	"testing"

	. "github.com/agatan/kestrel/internal/sema"
)

// The type utilities take directly encoded type variable and stub types (they have no slot in
// the type table, and TypeId.Data panics on them): the answers are those of the stored forms.
func TestUtilitiesTakeDirectlyEncodedTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	v1, v2 := AllocTypeVar(Name(0), 0, 0), AllocTypeVar(Name(0), 0, 0)
	tv, tvn, tv2 := TypeVariableType(v1, false), TypeVariableType(v1, true), TypeVariableType(v2, false)
	stub, stubSub := StubType(v1, false, false), StubType(v2, true, true)
	intT := ty("kotlin/Int")
	list := gen("kotlin/collections/List", inv(tv))
	for _, x := range []TypeId{tv, tvn, tv2, stub, stubSub} {
		if !x.IsDirect() {
			t.Fatalf("%v is not directly encoded", x)
		}
		if !ConeEquals(x, x) || ConeEquals(x, intT) || ConeEquals(intT, x) {
			t.Errorf("ConeEquals of %v", x)
		}
		if ClassIdOfType(x) != 0 || UnwrapLowerBound(x) != x || UnwrapToSimpleTypeUsingLowerBound(x) != x {
			t.Errorf("class/unwrap of %v", x)
		}
		if IsPrimitive(x) || IsPrimitiveNumberOrUnsignedNumberType(x) || IsUnsignedTypeOrNullableUnsignedType(x) || IsAny(x) || IsNothing(x) {
			t.Errorf("builtin checks of %v", x)
		}
		if IsMarkedNullable(x) != x.IsMarkedNullable() || func() bool { a := Attributes(x); return !a.IsEmpty() }() || IsDynamic(x) || IsClassLike(x) {
			t.Errorf("flags of %v", x)
		}
		if _, _, ok := FlexibleBounds(x); ok {
			t.Errorf("flexible bounds of %v", x)
		}
		if c.TypeDepth(x) != 1 || c.IsError(x) || c.IsPrimitiveType(x) {
			t.Errorf("context queries of %v", x)
		}
		if !c.Contains(x, func(y TypeId) bool { return y == x }) || Contains(intT, func(y TypeId) bool { return y == x }) {
			t.Errorf("Contains of %v", x)
		}
		if WithAttributes(x, Attrs{}) != x {
			t.Errorf("WithAttributes of %v", x)
		}
		_ = c.TypeConstructor(x)
		_ = c.CanBeNull(x, false)
		_ = RenderType(x)
	}
	if ConeEquals(tv, tvn) || ConeEquals(tv, tv2) || ConeEquals(stub, stubSub) || !ConeEquals(list, gen("kotlin/collections/List", inv(tv))) ||
		ConeEquals(list, gen("kotlin/collections/List", inv(tv2))) {
		t.Error("ConeEquals of distinct encoded types")
	}
	if dnn, ok := c.CreateDefinitelyNotNull(tvn, false); !ok || dnn.Kind() != KDefinitelyNotNull || dnn.Data().Original().TypeVar() != v1 {
		t.Errorf("definitely not null of %v: %v %v", tvn, dnn, ok)
	}
}
