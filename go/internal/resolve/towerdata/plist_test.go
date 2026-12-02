package towerdata

import (
	"slices"
	"testing"
)

// Versions of a persistent list keep their elements whatever is derived from them, and an
// element's address stays valid.
func TestPlistVersions(t *testing.T) {
	base := plistOf([]int{1, 2})
	a, aNode := base.push(3)
	b, _ := base.push(4)
	if got := a.outerFirst(); !slices.Equal(got, []int{1, 2, 3}) {
		t.Fatalf("a = %v", got)
	}
	if got := b.outerFirst(); !slices.Equal(got, []int{1, 2, 4}) {
		t.Fatalf("b = %v", got)
	}
	r, ok := a.replacedInnermost(func(x *int) bool { return *x == 2 }, 9)
	if !ok || !slices.Equal(r.outerFirst(), []int{1, 9, 3}) || !slices.Equal(a.outerFirst(), []int{1, 2, 3}) {
		t.Fatalf("replaced: r = %v, a = %v", r.outerFirst(), a.outerFirst())
	}
	if _, ok := a.replacedInnermost(func(x *int) bool { return *x == 7 }, 0); ok {
		t.Fatal("replaced an element that is not there")
	}
	if aNode.v != 3 {
		t.Fatal("a node changed")
	}
	var inner []int
	for x := range r.innerFirst() {
		inner = append(inner, *x)
	}
	if !slices.Equal(inner, []int{3, 9, 1}) || r.Len() != 3 {
		t.Fatalf("innerFirst = %v, len %d", inner, r.Len())
	}
	if last, ok := r.innermost(); !ok || *last != 3 {
		t.Fatal("innermost")
	}
}

// A replaced local scope is seen by the new version only, and its element points at it.
func TestContextReplaceLastLocalScope(t *testing.T) {
	var c Context
	c = c.AddLocalScope(NewLocalScope())
	before := c
	c = c.AddLocalVariable(1, 0)
	last, _ := c.LastLocalScope()
	old, _ := before.LastLocalScope()
	if len(last.properties) != 1 || len(old.properties) != 0 {
		t.Fatalf("variables: new %d, old %d", len(last.properties), len(old.properties))
	}
	for e := range c.ElementsInnerFirst() {
		if e.Scope.Kind == LocalScopeKind && e.Scope.Local != last {
			t.Fatal("the element does not point at the replaced scope")
		}
	}
}
