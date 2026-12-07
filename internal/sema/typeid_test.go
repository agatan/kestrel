package sema

import (
	"os/exec"
	"regexp"
	"strings"
	"testing"
)

// Interned types get the tag of their key (0 or the table tags 0x3-0x7), never a direct tag;
// the tag is read back as the kind and nullability, and the index under it is the table's.
func TestInternedTypeTags(t *testing.T) {
	param := TypeParamId(1)
	cases := []struct {
		t    TypeId
		tag  uint32
		kind TypeKind
		null bool
	}{
		{ClassType(ClassId(1), nil, false), TypeIdTagClass, KClass, false},
		{ClassType(ClassId(1), nil, true), TypeIdTagClassN, KClass, true},
		{ClassType(ClassId(2), []Projection{{Kind: ProjInvariant, Type: ClassType(ClassId(1), nil, false)}}, false), TypeIdTagGeneric, KClass, false},
		{ClassType(ClassId(2), []Projection{{Kind: ProjInvariant, Type: ClassType(ClassId(1), nil, false)}}, true), TypeIdTagGenericN, KClass, true},
		{TypeParameterType(param, false), TypeIdTagParameter, KTypeParameter, false},
		{TypeParameterType(param, true), TypeIdTagGlobal, KTypeParameter, true},
		{ClassTypeWithAttrs(ClassId(1), nil, false, &Attrs{Flags: AttrNoInfer}), TypeIdTagGlobal, KClass, false},
		{Intern(TypeSpec{Kind: KTypeVariable, Var: AllocTypeVar(Name(0), 0, 0), Attrs: &Attrs{Flags: AttrNoInfer}}), TypeIdTagGlobal, KTypeVariable, false},
	}
	for _, c := range cases {
		x := c.t
		if x.IsDirect() || !x.HasTableSlot() || x.Tag() != c.tag || x.Kind() != c.kind || x.IsMarkedNullable() != c.null {
			t.Errorf("type %#x: tag %d (want %d), kind %v, nullable %v", uint32(x), x.Tag(), c.tag, x.Kind(), x.IsMarkedNullable())
		}
		d := x.Data()
		if d.Kind != c.kind || d.Nullable != c.null || x.Value() != *d {
			t.Errorf("type %#x: stored %+v", uint32(x), *d)
		}
		// Canonical: the same key gives the same id, also through Spec.
		if Intern(d.Spec()) != x {
			t.Errorf("type %#x: interned again as %#x", uint32(x), uint32(Intern(d.Spec())))
		}
		if (c.tag == TypeIdTagClass || c.tag == TypeIdTagClassN || c.tag == TypeIdTagParameter) && x.TypeArguments() != nil {
			t.Errorf("type %#x has arguments", uint32(x))
		}
	}
	if TypeId(TypeIdLocalBit).Tag() < 0x8 || TypeId(TypeIdTagStub<<TypeIdTagShift).HasTableSlot() {
		t.Error("tag layout: the local bit or a direct tag reads as stored")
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
			// Value is a copy with the same contents; changing it changes no type.
			d := st.Value()
			if d.Kind != KStub || d.Var != v || d.Nullable != nullable || d.ForSubtyping != sub {
				t.Errorf("Value of %#x = %+v", uint32(st), d)
			}
			d.Var = 0
			if st.Value().Var != v {
				t.Error("Value of an encoded type is shared")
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
		if a.IsDirect() || a != b || a.TypeVar() != c.v || a.Kind() != c.kind || !a.Nullability() {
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
		if x.IsDirect() {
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

// Data has only the types of the table: an encoded id panics (it indexes past the chunk
// directory) instead of reading another type.
func TestDataOfEncodedTypePanics(t *testing.T) {
	for _, x := range []TypeId{TypeVariableType(AllocTypeVar(Name(0), 0, 0), false), StubType(1, true, true)} {
		func() {
			defer func() {
				if recover() == nil {
					t.Errorf("Data of %#x did not panic", uint32(x))
				}
			}()
			_ = x.Data().Kind
		}()
		if x.Value().Kind != x.Kind() {
			t.Errorf("Value of %#x", uint32(x))
		}
	}
}

// The accessors read all over the type system inline (Wave 2 W1a: a Data that calls out does
// not, and neither do the accessors built on it).
func TestHotAccessorsInline(t *testing.T) {
	gobin, err := exec.LookPath("go")
	if err != nil {
		t.Skip("no go command")
	}
	want := map[string][]string{
		"github.com/agatan/kestrel/internal/sema": {"TypeId.Data", "TypeId.Kind", "TypeId.Attrs", "TypeId.IsMarkedNullable",
			"TypeId.LowerBoundIfFlexible", "TypeId.UpperBoundIfFlexible", "(*TypeData).Attrs"},
		"github.com/agatan/kestrel/internal/sema/typesystem": {"FlexibleBounds"},
	}
	for pkg, fns := range want {
		out, err := exec.Command(gobin, "build", "-gcflags=-m", pkg).CombinedOutput()
		if err != nil {
			t.Fatalf("go build %s: %v\n%s", pkg, err, out)
		}
		for _, fn := range fns {
			re := regexp.MustCompile(`(?m)can inline ` + regexp.QuoteMeta(fn) + `( |$)`)
			if !re.Match(out) {
				var lines []string
				for _, l := range strings.Split(string(out), "\n") {
					if strings.Contains(l, fn) {
						lines = append(lines, l)
					}
				}
				t.Errorf("%s is not inlined:\n%s", fn, strings.Join(lines, "\n"))
			}
		}
	}
}

// Ids with a reserved tag (0x8-0xF) have no table slot: Data, Value and Index never read a
// type for them.
func TestReservedTagsHaveNoSlot(t *testing.T) {
	x := TypeId(TypeIdLocalBit | 5)
	if x.HasTableSlot() || x.IsDirect() {
		t.Fatalf("%#x: slot %v, direct %v", uint32(x), x.HasTableSlot(), x.IsDirect())
	}
	if x.Index() < 1<<TypeIdTagShift {
		t.Errorf("Index of %#x is a table index", uint32(x))
	}
	for name, f := range map[string]func(){"Data": func() { _ = x.Data().Kind }, "Value": func() { _ = x.Value() }} {
		func() {
			defer func() {
				if recover() == nil {
					t.Errorf("%s of %#x did not panic", name, uint32(x))
				}
			}()
			f()
		}()
	}
	for _, y := range []TypeId{ClassType(ClassId(1), nil, false), TypeParameterType(TypeParamId(2), true)} {
		if !y.HasTableSlot() {
			t.Errorf("%#x has no slot", uint32(y))
		}
	}
}
