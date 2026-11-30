package body

// The resolve pipeline after the header phases: STATUS -> IMPLICIT_TYPES_BODY_RESOLVE ->
// BODY_RESOLVE over all files (parallel per file), then the diagnostics of the resolved bodies
// in deterministic order (pipeline.rs of the Rust port).
//
// The scope sessions of the resolver compute implicit return types through the body phase
// (Resolver.InstallImplicitReturnTypes), so that member scopes (fake overrides of members with
// implicit types) and body resolution share one implicit type computation.

import (
	"cmp"
	"fmt"
	"runtime"
	"runtime/debug"
	"slices"
	"sync"
	"time"

	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

// CreatePhase creates the body phase over a resolver (after the header phases) and installs it as
// the implicit return type computation of the resolver's scope sessions.
func CreatePhase(r *resolver.Resolver) *Phase {
	p := NewPhase(r)
	r.InstallImplicitReturnTypes(func(s sema.CallableSymbol) sema.TypeId { return ReturnType(p, s) })
	return p
}

// FileFailure is a file whose resolution panicked (an internal error), with the panic value and
// stack.
type FileFailure struct {
	File  sema.FileId
	Value any
	Stack string
}

func (f FileFailure) Error() string {
	return fmt.Sprintf("file %d: panic: %v\n%s", f.File, f.Value, f.Stack)
}

// Timings are the durations of the phases of Run.
type Timings struct {
	Status, ImplicitTypes, BodyResolve time.Duration
	Failures                           []FileFailure
}

type fileRef struct {
	session sema.SessionId
	idx     uint32
	size    int
}

// resolveFileGuarded resolves one file; a panic is turned into an internal error of that file
// (the other files are still resolved, the failure is reported by the caller).
func resolveFileGuarded(p *Phase, f fileRef, implicit bool) (failure *FileFailure) {
	defer func() {
		if v := recover(); v != nil {
			failure = &FileFailure{File: p.R.Session(f.session).File(f.idx).Id, Value: v, Stack: string(debug.Stack())}
		}
	}()
	ResolveFile(p, f.session, f.idx, implicit)
	return nil
}

// allFiles are the files of all sessions, largest bodies first (scheduled one file per task: a
// big file started last would leave the other workers idle at the end of a phase; files are
// resolved independently, so the order changes no result).
func allFiles(r *resolver.Resolver) []fileRef {
	var files []fileRef
	for _, s := range r.Sessions {
		for i, f := range s.Sources.Files {
			size := 0
			for j := range f.Bodies {
				size += len(f.Bodies[j].Exprs)
			}
			files = append(files, fileRef{s.Id, uint32(i), size})
		}
	}
	slices.SortStableFunc(files, func(a, b fileRef) int { return cmp.Compare(b.size, a.size) })
	return files
}

// Run runs STATUS, IMPLICIT_TYPES and BODY_RESOLVE over all files.
func Run(p *Phase, parallel bool) Timings {
	return RunFor(p, parallel, func(sema.SessionId) bool { return true })
}

// RunFor is Run with BODY_RESOLVE only for the files of sessions selected by body. STATUS and
// IMPLICIT_TYPES still run over all files, so every non-local declaration has its type as after a
// full run; bodies of the other sessions are only resolved on demand (implicit types).
func RunFor(p *Phase, parallel bool, body func(sema.SessionId) bool) Timings {
	var t Timings
	t0 := time.Now()
	if parallel {
		resolver.RunStatusPhase(p.R)
	} else {
		resolver.RunStatusPhaseSequential(p.R)
	}
	files := allFiles(p.R)
	t1 := time.Now()
	runPhase := func(files []fileRef, implicit bool) {
		if !parallel {
			for _, f := range files {
				if x := resolveFileGuarded(p, f, implicit); x != nil {
					t.Failures = append(t.Failures, *x)
				}
			}
			return
		}
		var mu sync.Mutex
		var wg sync.WaitGroup
		next := make(chan fileRef)
		for w := 0; w < runtime.GOMAXPROCS(0); w++ {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for f := range next {
					if x := resolveFileGuarded(p, f, implicit); x != nil {
						mu.Lock()
						t.Failures = append(t.Failures, *x)
						mu.Unlock()
					}
				}
			}()
		}
		for _, f := range files {
			next <- f
		}
		close(next)
		wg.Wait()
	}
	runPhase(files, true)
	t2 := time.Now()
	var bodyFiles []fileRef
	for _, f := range files {
		if body(f.session) {
			bodyFiles = append(bodyFiles, f)
		}
	}
	runPhase(bodyFiles, false)
	t3 := time.Now()
	t.Status, t.ImplicitTypes, t.BodyResolve = t1.Sub(t0), t2.Sub(t1), t3.Sub(t2)
	slices.SortFunc(t.Failures, func(a, b FileFailure) int { return cmp.Compare(a.File, b.File) })
	return t
}

func compareDiagnostics(a, b *resolver.Diagnostic) int {
	if c := cmp.Compare(a.File, b.File); c != 0 {
		return c
	}
	if c := cmp.Compare(a.Source.Src, b.Source.Src); c != 0 {
		return c
	}
	if c := cmp.Compare(a.Factory, b.Factory); c != 0 {
		return c
	}
	if c := slices.Compare(a.Args, b.Args); c != 0 {
		return c
	}
	return cmp.Compare(a.Repeat, b.Repeat)
}

// CollectDiagnostics are the diagnostics of all resolved bodies of the given files, sorted by
// (file, node, factory, arguments) without duplicates.
func CollectDiagnostics(p *Phase, files []sema.FileId) []resolver.Diagnostic {
	var out []resolver.Diagnostic
	for _, f := range files {
		for _, b := range p.FileResults(f) {
			out = BodyDiagnostics(f, b, out)
		}
	}
	resolver.ExpandDeferredArgs(p.R, out)
	slices.SortStableFunc(out, func(a, b resolver.Diagnostic) int { return compareDiagnostics(&a, &b) })
	return slices.CompactFunc(out, func(a, b resolver.Diagnostic) bool { return compareDiagnostics(&a, &b) == 0 })
}
