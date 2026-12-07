package body

import (
	"testing"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// A leased file is not released, nor a failed one; a released file gives no lease, and its producers and
// readers panic instead of reading released bodies.
func TestBodyLeases(t *testing.T) {
	if !EvictionEnabled() {
		t.Skip("KESTREL_DISABLE_BODY_EVICT")
	}
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: "a.kt", Text: "fun f(): Int { return 1 }\n"}}, Language: resolver.DefaultLanguageVersionSettings()}
	pr, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, nil, resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		t.Fatal(err)
	}
	resolver.RunHeaderPhasesSequential(pr.Resolver)
	p := CreatePhase(pr.Resolver)
	file := pr.Resolver.Session(0).File(0).Id
	bodies := pr.Resolver.HirFile(file).ReleasableBodies()
	if len(bodies) != 1 {
		t.Fatalf("releasable bodies = %v", bodies)
	}
	ran := false
	RunPipelined(p, func(sema.SessionId) bool { return true }, func() {}, func(f sema.FileId) {
		ran = true
		lease, ok := p.AcquireBody(f)
		if !ok {
			t.Error("no lease on a resident file")
			return
		}
		if p.TryEvict(f) {
			t.Error("released a leased file")
			return
		}
		lease.Release()
		// A file whose resolution failed keeps its bodies (its declarations may be unresolved).
		p.fileBodies(f).failed = true
		if p.TryEvict(f) {
			t.Error("released a failed file")
			return
		}
		p.fileBodies(f).failed = false
		if !p.TryEvict(f) {
			t.Error("kept a done file without leases")
			return
		}
		if _, ok := p.AcquireBody(f); ok {
			t.Error("lease on a released file")
			return
		}
		mustPanic(t, "Resolved", func() { p.Resolved(f, bodies[0]) })
		mustPanic(t, "ResolveFile", func() { ResolveFile(p, 0, 0, false) })
	})
	if !ran {
		t.Fatal("after did not run")
	}
}

func mustPanic(t *testing.T, what string, f func()) {
	t.Helper()
	defer func() {
		if recover() == nil {
			t.Errorf("%s did not panic", what)
		}
	}()
	f()
}
