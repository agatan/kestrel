package body

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
)

// An assignment whose left-hand side is missing has no call shape, and the ref of a missing
// expression has no expression (review of Phase 7 part 3: unchecked bounds).
func TestAssignmentWithoutLValue(t *testing.T) {
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: "a.kt", Text: "fun f() {}\n"}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, nil, resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		t.Fatal(err)
	}
	resolver.RunHeaderPhasesSequential(p.Resolver)
	b := NewTransformer(CreatePhase(p.Resolver), 0, 0, false)
	if e := b.ExprOf(0); e != nil {
		t.Fatalf("ExprOf(0) = %+v", e)
	}
	b.Arena = hir.Body{}
	rvalue := b.Alloc(hir.Source{}, &hir.Unit{}, 0)
	assignment := b.Alloc(hir.Source{}, &hir.Assignment{RValue: rvalue}, 0)
	if _, ok := b.callShape(b.Xref(assignment)); ok {
		t.Fatal("call shape of an assignment without left-hand side")
	}
}
