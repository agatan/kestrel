package resolver

import (
	"sort"
	"testing"

	"github.com/agatan/ktrs/go/internal/sema"
)

func TestFormatsMessages(t *testing.T) {
	if m, _ := RenderMessage("USELESS_CAST", nil); m != "Cast is redundant." {
		t.Fatal(m)
	}
	if m, _ := RenderMessage("RETURN_TYPE_MISMATCH", []string{"Int", "String", "", ""}); m != "Return type mismatch: expected 'Int', actual 'String'." {
		t.Fatal(m)
	}
	if m := FormatMessage("'{0}' is ''{0}''", []string{"x"}); m != "{0} is 'x'" {
		t.Fatal(m)
	}
	if !sort.SliceIsSorted(messageTable, func(i, j int) bool { return messageTable[i].factory < messageTable[j].factory }) {
		t.Fatal("message table must be sorted")
	}
	choice := "{0,choice,0#No type arguments|1#One type argument|1<{0,number,integer} type arguments} expected for ''{1}''."
	for _, c := range [][2]string{{"0", "No type arguments expected for 'A'."}, {"1", "One type argument expected for 'A'."}, {"3", "3 type arguments expected for 'A'."}} {
		if m := FormatMessage(choice, []string{c[0], "A"}); m != c[1] {
			t.Fatal(m)
		}
	}
}

// R17: TYPE_PARAMETER_OWNER_SYMBOL of a type parameter of an anonymous object renders the object
// with its supertypes without a resolver (FirRenderer.visitAnonymousObject); the Rust port panics.
func TestRenderTypeParameterOwnerOfAnonymousObject(t *testing.T) {
	tp := sema.AllocTypeParam(sema.NewName("T"), sema.Invariant, false)
	id := sema.NewClassId(sema.ParseFqName("p"), sema.FqNameOf(sema.NewName("<anonymous>")), true)
	object := sema.AllocClass(id, sema.Origin{Kind: sema.OriginLocal}, sema.ClassLikeKind{Tag: sema.LikeAnonymousObject}, []sema.TypeParamId{tp}, func(d *sema.ClassData) {
		d.Supertypes.Set([]sema.TypeId{sema.ClassType(sema.StandardClassIDs().Any, nil, false)})
	})
	tp.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerClass, Class: object})
	if got, want := RenderTypeParameterOwner(ClassSym(object)), "object : Any"; got != want {
		t.Fatalf("got %q, want %q", got, want)
	}
}
