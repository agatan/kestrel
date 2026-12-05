package sema

import "testing"

// Interned types use tag 0 only: the tags above it stay free for directly encoded types.
func TestInternedTypesAreGlobal(t *testing.T) {
	ts := []TypeId{
		ClassType(ClassId(1), nil, false),
		TypeParameterType(TypeParamId(1), false),
		Intern(TypeSpec{Kind: KTypeVariable, Var: AllocTypeVar(Name(0), 0, 0), Attrs: &Attrs{Flags: AttrNoInfer}}),
	}
	for _, x := range ts {
		if !x.IsGlobal() || x.Tag() != TypeIdTagGlobal || uint32(x)&TypeIdIndexMask != uint32(x) {
			t.Errorf("type %d: tag %d, global %v", x, x.Tag(), x.IsGlobal())
		}
	}
	if TypeId(TypeIdLocalBit).Tag() < 0x8 || TypeId(TypeIdTagStub<<TypeIdTagShift).IsGlobal() {
		t.Error("tag layout: the local bit or a direct tag reads as global")
	}
}

// Type variable and stub types without attributes are encoded in the id, whichever way they
// are made (canonical: never interned too), and read back without the table.
func TestDirectlyEncodedTypes(t *testing.T) {
	v := AllocTypeVar(Name(0), 0, 0)
	before := TypeCount()
	for _, nullable := range []bool{false, true} {
		tv := TypeVariableType(v, nullable)
		if tv.Tag() != TypeIdTagTypeVariable || tv != Intern(TypeSpec{Kind: KTypeVariable, Var: v, Nullable: nullable}) ||
			tv != Intern(TypeSpec{Kind: KTypeVariable, Var: v, Nullable: nullable, Attrs: &Attrs{}}) {
			t.Fatalf("type variable type %#x (nullable %v) is not canonical", uint32(tv), nullable)
		}
		if tv.Kind() != KTypeVariable || tv.TypeVar() != v || tv.Nullability() != nullable || !tv.Attrs().IsEmpty() {
			t.Errorf("type variable type %#x reads back as %v %v %v", uint32(tv), tv.Kind(), tv.TypeVar(), tv.Nullability())
		}
		if tv.WithMarkedNullable(!nullable) != TypeVariableType(v, !nullable) {
			t.Errorf("WithMarkedNullable of %#x", uint32(tv))
		}
		for _, sub := range []bool{false, true} {
			st := StubType(v, nullable, sub)
			if st.Tag() != TypeIdTagStub || st != Intern(TypeSpec{Kind: KStub, Var: v, Nullable: nullable, ForSubtyping: sub}) {
				t.Fatalf("stub type %#x is not canonical", uint32(st))
			}
			sv, ssub, ok := st.Stub()
			if !ok || sv != v || ssub != sub || st.Kind() != KStub || st.TypeVar() != v || st.Nullability() != nullable {
				t.Errorf("stub type %#x reads back as %v %v %v", uint32(st), sv, ssub, ok)
			}
			// Data is a copy with the same contents; changing it changes no type.
			d := st.Data()
			if d.Kind != KStub || d.Var != v || d.Nullable != nullable || d.ForSubtyping != sub {
				t.Errorf("Data of %#x = %+v", uint32(st), *d)
			}
			d.Var = 0
			if st.Data().Var != v {
				t.Error("Data of an encoded type is shared")
			}
			if Intern(d.Spec()) == st {
				t.Error("a changed copy is the encoded type")
			}
		}
	}
	// The only slots taken: the four changed stub copies above (Var 0 is not encodable).
	if n := TypeCount(); n != before+4 {
		t.Errorf("encoded types took %d slots of the global table", n-before-4)
	}
}

// Variables past the encodable range fall back to the table (still canonical: one id each).
func TestDirectEncodingOverflow(t *testing.T) {
	for _, c := range []struct {
		kind TypeKind
		v    TypeVarId
	}{{KTypeVariable, 1 << 26}, {KTypeVariable, 1<<26 + 7}, {KStub, 1 << 24}, {KStub, 1<<25 + 3}} {
		a := Intern(TypeSpec{Kind: c.kind, Var: c.v, Nullable: true})
		var b TypeId
		if c.kind == KTypeVariable {
			b = TypeVariableType(c.v, true)
		} else {
			b = StubType(c.v, true, false)
		}
		if !a.IsGlobal() || a != b || a.TypeVar() != c.v || a.Kind() != c.kind || !a.Nullability() {
			t.Errorf("var %d of kind %d: %#x / %#x", c.v, c.kind, uint32(a), uint32(b))
		}
	}
	// The last encodable variables are encoded.
	if TypeVariableType(1<<26-1, false).Tag() != TypeIdTagTypeVariable || StubType(1<<24-1, false, true).Tag() != TypeIdTagStub {
		t.Error("the last encodable variable is not encoded")
	}
}

// TypeBoolMemo never indexes its store with an encoded id (it computes the value).
func TestTypeBoolMemoEncodedTypes(t *testing.T) {
	var m TypeBoolMemo
	calls := 0
	f := func(TypeId) bool { calls++; return true }
	for _, x := range []TypeId{TypeVariableType(1<<26-1, true), StubType(1<<24-1, true, true), TypeId(TypeIdLocalBit | 5)} {
		if !m.Get(x, f) {
			t.Errorf("memo of %#x", uint32(x))
		}
	}
	if calls != 3 {
		t.Errorf("calls = %d", calls)
	}
}

// Fields of the interning key the id does not hold keep the type in the table, distinct from
// the encoded one.
func TestDirectEncodingKeepsKeyFields(t *testing.T) {
	v := AllocTypeVar(Name(0), 0, 0)
	for _, spec := range []TypeSpec{
		{Kind: KTypeVariable, Var: v, ForSubtyping: true},
		{Kind: KTypeVariable, Var: v, ErrNullable: BoolTrue},
		{Kind: KStub, Var: v, ForSubtyping: true, ErrNullable: BoolFalse},
	} {
		x := Intern(spec)
		if !x.IsGlobal() {
			t.Fatalf("%+v encoded as %#x", spec, uint32(x))
		}
		d := x.Data()
		if d.ForSubtyping != spec.ForSubtyping || d.ErrNullable != spec.ErrNullable || x != Intern(spec) {
			t.Errorf("%+v stored as %+v", spec, *d)
		}
		plain := spec
		plain.ErrNullable = BoolUnknown
		if spec.Kind == KTypeVariable {
			plain.ForSubtyping = false
		}
		if Intern(plain) == x {
			t.Errorf("%+v is the same type as %+v", spec, plain)
		}
	}
}
