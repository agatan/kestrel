package sema

import "testing"

func TestNames(t *testing.T) {
	if NewName("<init>") != KnownInit || NewName("invoke") != KnownInvoke || KnownEnum.String() != "Enum" || KnownEmpty.String() != "" {
		t.Fatal("known names")
	}
	if Identifier("`a b`").String() != "a b" {
		t.Fatal("identifier")
	}
	f := ParseFqName("kotlin.collections.List")
	if f.String() != "kotlin.collections.List" || f.ShortName().String() != "List" {
		t.Fatal(f)
	}
	if p, _ := f.Parent(); p != ParseFqName("kotlin.collections") {
		t.Fatal("parent")
	}
	c := ParseClassId("kotlin/collections/Map.Entry")
	if c.Package() != ParseFqName("kotlin.collections") || c.ShortName().String() != "Entry" || c.String() != "kotlin/collections/Map.Entry" {
		t.Fatal(c)
	}
	if o, ok := c.Outer(); !ok || o != ParseClassId("kotlin/collections/Map") {
		t.Fatal("outer")
	}
	if c.FqName() != ParseFqName("kotlin.collections.Map.Entry") || !c.IsNested() {
		t.Fatal("fq name")
	}
	if ParseFqName("").String() != "" || !ParseFqName("").IsRoot() || ParseFqName("a.b").SlashString() != "a/b" {
		t.Fatal("root/slash")
	}
}

func TestHashConsing(t *testing.T) {
	str := ParseClassId("kotlin/String")
	list := ParseClassId("kotlin/collections/List")
	s := ClassType(str, nil, false)
	a := ClassType(list, []Projection{OutOf(s)}, false)
	b := ClassType(list, []Projection{OutOf(s)}, false)
	if a != b || a == a.WithMarkedNullable(true) || a.WithMarkedNullable(true).WithMarkedNullable(false) != a || a.ClassId() != list {
		t.Fatal("hash consing")
	}
	if ErrorType(ErrorKind{Tag: ErrUninferred}) == ErrorType(ErrorKind{Tag: ErrUninferred}) {
		t.Fatal("errors are distinct")
	}
	if got := RenderType(ClassType(list, []Projection{InOf(s), StarProjection}, true)); got != "kotlin.collections.List<in kotlin.String, *>?" {
		t.Fatal(got)
	}
	attrs := &Attrs{Flags: AttrExact}
	if a.WithAttrs(attrs) == a || a.WithAttrs(attrs).WithAttrs(nil) != a || !a.WithAttrs(attrs).Attrs().Equal(attrs) {
		t.Fatal("attrs")
	}
}

func TestStandardClassIds(t *testing.T) {
	ids := StandardClassIDs()
	if ids.Any.String() != "kotlin/Any" || ids.MutableMapEntry.String() != "kotlin/collections/MutableMap.MutableEntry" ||
		ids.PrimitiveArrayTypeByElementType[ids.Int].String() != "kotlin/IntArray" ||
		ids.UnsignedArrayTypeByElementType[ids.UInt].String() != "kotlin/UIntArray" ||
		ids.Collections.MutableCollectionToBaseCollection[ids.MutableList] != ids.List ||
		ids.FunctionN(2).String() != "kotlin/Function2" || ids.SuspendFunctionN(0).String() != "kotlin/coroutines/SuspendFunction0" {
		t.Fatal("ids")
	}
	for c, want := range map[ClassId]int{ids.FunctionN(3): int(FunctionKind), ids.KSuspendFunctionN(1): int(KSuspendFunctionKind), ids.KFunctionN(1): int(KFunctionKind), ids.Function: -1, ids.KFunction: -1, ids.String: -1} {
		k, ok := FunctionTypeKindOf(c)
		if (want < 0) == ok || (ok && int(k) != want) {
			t.Errorf("%v: %v %v", c, k, ok)
		}
	}
}

func TestAttrsInternKeyHasDesugaring(t *testing.T) {
	any := ParseClassId("kotlin/Any")
	src := func(d Desugaring) *Attrs {
		return &Attrs{Source: &TypeArgumentSource{Source: FakeSource(Src(3), d)}}
	}
	a := ClassTypeWithAttrs(any, nil, false, src(1))
	b := ClassTypeWithAttrs(any, nil, false, src(2))
	if a == b || a.Attrs().Source.Source.D != 1 || b.Attrs().Source.Source.D != 2 {
		t.Fatal("attributes differing only in the desugaring kind of their source were merged")
	}
}

func TestArenaIdRange(t *testing.T) {
	if ExprIdOf(0) != 1 || ExprIdOf(0).Idx() != 0 {
		t.Fatal("slot 0")
	}
	defer func() {
		if recover() == nil {
			t.Fatal("slot MaxUint32-1 wrapped to the reserved id 0 instead of panicking")
		}
	}()
	ExprIdOf(1<<32 - 1)
}

func TestCapturedSupertypesAreCopied(t *testing.T) {
	any := ClassType(ParseClassId("kotlin/Any"), nil, false)
	str := ClassType(ParseClassId("kotlin/String"), nil, false)
	ts := []TypeId{any}
	c := AllocCapturedConstructor(StarProjection, 0, CaptureForSubtyping, 0)
	c.InitSupertypes(ts)
	ts[0] = str
	if got := c.Supertypes(); len(got) != 1 || got[0] != any || cap(got) != 1 {
		t.Fatal("captured supertypes alias the caller's slice")
	}
}
