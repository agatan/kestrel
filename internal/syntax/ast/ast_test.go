package ast

import (
	"fmt"
	"testing"

	"github.com/agatan/kestrel/internal/syntax"
)

func parse(t *testing.T, src string) *syntax.Tree {
	t.Helper()
	tr, err := syntax.ParseFile([]byte(src))
	if err != nil {
		t.Fatal(err)
	}
	return tr
}

// must unwraps an accessor's (value, ok); a missing value fails the test with a panic.
func must[T any](v T, ok bool) T {
	if !ok {
		panic(fmt.Sprintf("missing %T", v))
	}
	return v
}

func eq[T comparable](t *testing.T, got, want T) {
	t.Helper()
	if got != want {
		t.Fatalf("got %v, want %v", got, want)
	}
}

// The cases of crates/kestrel_syntax/src/ast/tests.rs.
func TestNavigatesFunction(t *testing.T) {
	tr := parse(t, "fun <T> String.foo(a: Int = 1, vararg b: T): Int = a + 1\n")
	file := must(RootFile(tr))
	decl := must(file.Declarations(tr).First())
	f := must(AsKtNamedFunction(tr, syntax.NodeID(decl)))
	eq(t, must(f.Name(tr)), "foo")
	eq(t, f.HasBlockBody(tr), false)
	eq(t, f.IsLocal(tr), false)
	eq(t, must(f.ReceiverTypeReference(tr)).Text(tr), "String")
	eq(t, must(f.TypeReference(tr)).Text(tr), "Int")
	params := f.ValueParameters(tr).Collect(nil)
	eq(t, len(params), 2)
	eq(t, must(params[0].DefaultValue(tr)).Text(tr), "1")
	eq(t, params[1].IsVarArg(tr), true)
	body := must(AsKtBinaryExpression(tr, syntax.NodeID(must(f.BodyExpression(tr)))))
	eq(t, must(body.OperationToken(tr)), syntax.PLUS)
	eq(t, must(body.Left(tr)).Text(tr), "a")
	eq(t, must(body.Right(tr)).Text(tr), "1")
}

func TestNavigatesClassAndCalls(t *testing.T) {
	tr := parse(t, "class A(val x: Int) : B(x), C by d {\n  companion object\n  fun f() { g<Int>(1, y = 2) { it } }\n}\n")
	file := must(RootFile(tr))
	c := must(AsKtClassOrObject(tr, syntax.NodeID(must(file.Declarations(tr).First()))))
	eq(t, must(c.Name(tr)), "A")
	ps := c.PrimaryConstructorParameters(tr).Collect(nil)
	eq(t, len(ps), 1)
	eq(t, ps[0].HasValOrVar(tr), true)
	entries := c.SuperTypeListEntries(tr).Collect(nil)
	eq(t, len(entries), 2)
	must(entries[0].AsCallEntry(tr))
	eq(t, must(must(entries[1].AsDelegatedEntry(tr)).DelegateExpression(tr)).Text(tr), "d")
	decls := c.Declarations(tr).Collect(nil)
	comp := must(AsKtObjectDeclaration(tr, syntax.NodeID(decls[0])))
	eq(t, comp.IsCompanion(tr), true)
	eq(t, must(comp.Name(tr)), "Companion")
	f := must(AsKtNamedFunction(tr, syntax.NodeID(decls[1])))
	block := must(f.BodyBlockExpression(tr))
	call := must(AsKtCallExpression(tr, syntax.NodeID(must(block.FirstStatement(tr)))))
	eq(t, must(call.CalleeExpression(tr)).Text(tr), "g")
	args := call.ValueArguments(tr).Collect(nil)
	eq(t, len(args), 3)
	eq(t, must(must(args[1].ArgumentName(tr)).AsName(tr)), "y")
	eq(t, args[2].IsLambdaArgument(tr), true)
	must(args[2].LambdaExpression(tr))
	eq(t, call.TypeArguments(tr).Count(), 1)
}

func TestLocality(t *testing.T) {
	tr := parse(t, "fun f() { class L { fun m() {} }; val x = object { val y = 1 } }\nclass T { val p = 1 }\n")
	type local struct {
		name  string
		local bool
	}
	var got []local
	for i := 1; i < tr.Len(); i++ {
		n := syntax.NodeID(i)
		d, ok := AsKtDeclaration(tr, n)
		if !ok {
			continue
		}
		if k := tr.Kind(n); k == syntax.CLASS || k == syntax.PROPERTY || k == syntax.FUN {
			name, ok := d.Name(tr)
			if !ok {
				name = "?"
			}
			got = append(got, local{name, d.IsLocal(tr)})
		}
	}
	want := []local{{"f", false}, {"L", true}, {"m", true}, {"x", true}, {"y", true}, {"T", false}, {"p", false}}
	if len(got) != len(want) {
		t.Fatalf("got %v", got)
	}
	for i := range want {
		eq(t, got[i], want[i])
	}
}

// Sequences, casts and accessors allocate nothing.
func TestAccessorsAllocateNothing(t *testing.T) {
	tr := parse(t, "@A class C(val x: Int) : B() {\n  private fun f(a: Int, b: String) = g(a, b) { it }\n  val p: Int get() = 1\n}\n")
	n := testing.AllocsPerRun(100, func() {
		for i := 0; i < tr.Len(); i++ {
			id := syntax.NodeID(i)
			if f, ok := AsKtNamedFunction(tr, id); ok {
				for p := range f.ValueParameters(tr).All() {
					_, _ = p.Name(tr)
				}
				_, _ = f.VisibilityModifierType(tr)
				_ = f.AnnotationEntries(tr).Count()
			}
			if c, ok := AsKtCallExpression(tr, id); ok {
				_ = c.ValueArguments(tr).Count()
			}
			if c, ok := AsKtClassOrObject(tr, id); ok {
				_ = c.Declarations(tr).Count()
				_ = c.SuperTypeListEntries(tr).Count()
				_ = c.AnnotationEntries(tr).Count()
			}
		}
	})
	if n != 0 {
		t.Fatalf("%v allocations per walk", n)
	}
}
