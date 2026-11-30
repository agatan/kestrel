package resolver

// Port of phases/mod.rs: the header resolve phases (FirResolvePhase IMPORTS, SUPER_TYPES,
// SEALED_CLASS_INHERITORS, TYPES and the annotations) over all sessions, parallel per file.
// Phases are separated by barriers, as upstream runs each phase over the whole module before
// the next one; within a phase, declarations of other files are resolved on demand
// (SUPERTYPES).

import (
	"runtime"
	"sync"
	"time"

	"github.com/agatan/ktrs/go/internal/sema"
)

// HeaderTimings are the wall times of the header phases.
type HeaderTimings struct {
	Imports, Supertypes, Sealed, Types, ImportChecks time.Duration
}

type fileRef struct {
	session sema.SessionId
	idx     uint32
}

func allFiles(r *Resolver) []fileRef {
	var out []fileRef
	for _, s := range r.Sessions {
		for i := range s.Sources.Files {
			out = append(out, fileRef{s.Id, uint32(i)})
		}
	}
	return out
}

// parallel runs f for every item on GOMAXPROCS goroutines.
func parallel[T any](items []T, f func(T)) {
	workers := min(runtime.GOMAXPROCS(0), len(items))
	if workers <= 1 {
		for _, x := range items {
			f(x)
		}
		return
	}
	var next sync.Mutex
	i := 0
	var wg sync.WaitGroup
	for range workers {
		wg.Go(func() {
			for {
				next.Lock()
				if i >= len(items) {
					next.Unlock()
					return
				}
				x := items[i]
				i++
				next.Unlock()
				f(x)
			}
		})
	}
	wg.Wait()
}

// runGenerationPhase is COMPILER_REQUIRED_ANNOTATIONS + COMPANION_GENERATION (compiler plugin
// declarations), then the class memos are cleared so generated classes become visible.
func runGenerationPhase(r *Resolver) {
	for _, s := range r.Sessions {
		if s.Plugins.Enabled() {
			panic("resolver: compiler plugin emulations are not ported yet (plugins/generation.rs)")
		}
	}
	r.ClearClassMemos()
}

// RunHeaderPhases runs the header phases for every file of every session.
func RunHeaderPhases(r *Resolver) HeaderTimings {
	files := allFiles(r)
	var t HeaderTimings
	t0 := time.Now()
	parallel(files, func(f fileRef) { FileImportsOf(r, f.session, f.idx) })
	runGenerationPhase(r)
	t1 := time.Now()
	parallel(files, func(f fileRef) { ResolveSupertypesOfFile(r, f.session, f.idx) })
	t2 := time.Now()
	parallel(r.Sessions, func(s *ResolveSession) { ResolveSealedOfSession(r, s.Id) })
	t3 := time.Now()
	parallel(files, func(f fileRef) { ResolveTypesOfFile(r, f.session, f.idx) })
	parallel(files, func(f fileRef) { ResolveAnnotationsOfFile(r, f.session, f.idx) })
	t4 := time.Now()
	parallel(files, func(f fileRef) { r.Sink.ReportAll(CheckImports(r, f.session, f.idx)) })
	t5 := time.Now()
	t.Imports, t.Supertypes, t.Sealed, t.Types, t.ImportChecks = t1.Sub(t0), t2.Sub(t1), t3.Sub(t2), t4.Sub(t3), t5.Sub(t4)
	return t
}

// RunHeaderPhasesSequential is the sequential variant (upstream order; conformance runs).
func RunHeaderPhasesSequential(r *Resolver) {
	files := allFiles(r)
	for _, f := range files {
		FileImportsOf(r, f.session, f.idx)
	}
	runGenerationPhase(r)
	for _, f := range files {
		ResolveSupertypesOfFile(r, f.session, f.idx)
	}
	for _, s := range r.Sessions {
		ResolveSealedOfSession(r, s.Id)
	}
	for _, f := range files {
		ResolveTypesOfFile(r, f.session, f.idx)
	}
	for _, f := range files {
		ResolveAnnotationsOfFile(r, f.session, f.idx)
	}
	for _, f := range files {
		r.Sink.ReportAll(CheckImports(r, f.session, f.idx))
	}
}
