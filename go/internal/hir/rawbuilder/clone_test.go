package rawbuilder

import (
	"reflect"
	"testing"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// Clone copies arenas deeply: equal values, no shared payloads.
func TestBodyCloneIsDeep(t *testing.T) {
	src := `class A { fun f(x: Int, vararg y: String) = listOf(x, *y).map { it + 1 }.also { if (it.isEmpty()) return@also else when (val z = it) { is List<*> -> z else -> null } } }`
	tree, err := syntax.ParseFile([]byte(src))
	if err != nil {
		t.Fatal(err)
	}
	f := BuildFile(tree, sema.FileIdOf(0))
	if len(f.Bodies) == 0 {
		t.Fatal("no bodies")
	}
	for i := range f.Bodies {
		b := &f.Bodies[i]
		c := b.Clone()
		if !reflect.DeepEqual(*b, c) {
			t.Fatalf("body %d: clone differs", i)
		}
		for j := range c.Exprs {
			if call, ok := c.Exprs[j].Kind.(*hir.Call); ok {
				if call == b.Exprs[j].Kind.(*hir.Call) {
					t.Fatal("payload shared")
				}
				if len(call.Arguments) > 0 {
					call.Arguments[0].Expr = 0
					if b.Exprs[j].Kind.(*hir.Call).Arguments[0].Expr == 0 {
						t.Fatal("argument slice shared")
					}
				}
			}
		}
	}
}
