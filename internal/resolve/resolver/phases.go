package resolver

// Port of phases/mod.rs: the header resolve phases (FirResolvePhase IMPORTS, SUPER_TYPES,
// SEALED_CLASS_INHERITORS, TYPES and the annotations) over all sessions, parallel per file.
// Phases are separated by barriers, as upstream runs each phase over the whole module before
// the next one; within a phase, declarations of other files are resolved on demand
// (SUPERTYPES).

import (
	"cmp"
	"runtime"
	"slices"
	"sync"
	"time"

	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/sema"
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

// largestFilesFirst orders files by size (imports, declarations and expressions), largest first:
// the parallel phases take one file per task, and a big file started last would leave the other
// workers idle at the end of a phase. Files are resolved independently, so the order changes no
// result.
func largestFilesFirst(r *Resolver, files []fileRef) []fileRef {
	size := func(f fileRef) int {
		file := r.Sessions[f.session].Sources.Files[f.idx]
		n := 8*len(file.Imports) + len(file.Arena.Decls) + len(file.Arena.TypeRefs)
		for i := range file.Bodies {
			n += len(file.Bodies[i].Decls) + len(file.Bodies[i].TypeRefs)
		}
		return n
	}
	out := slices.Clone(files)
	slices.SortStableFunc(out, func(a, b fileRef) int { return cmp.Compare(size(b), size(a)) })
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

// RunHeaderPhases runs the header phases for every file of every session.
func RunHeaderPhases(r *Resolver) HeaderTimings { return RunHeaderPhasesDeferringImportChecks(r, nil) }

// RunHeaderPhasesDeferringImportChecks is RunHeaderPhases where the files of the sessions
// deferred selects (nil: none) get only the import checks that read header-phase state
// (CheckImportsPart with ImportsOfHeaderState): their caller runs the rest (ImportsOfFixedState)
// for each such file itself, later, and owns those diagnostics (they never reach the sink).
func RunHeaderPhasesDeferringImportChecks(r *Resolver, deferred func(sema.SessionId) bool) HeaderTimings {
	// Largest files first (see largestFilesFirst). The phases' diagnostics render the symbols of
	// other files when they are taken (DeferredSymRendering), so the order changes no text.
	files := largestFilesFirst(r, allFiles(r))
	var t HeaderTimings
	t0 := time.Now()
	perfcount.SetPhase("imports")
	parallel(files, func(f fileRef) { FileImportsOf(r, f.session, f.idx) })
	runGenerationPhase(r)
	t1 := time.Now()
	perfcount.SetPhase("supertypes")
	parallel(files, func(f fileRef) { ResolveSupertypesOfFile(r, f.session, f.idx) })
	t2 := time.Now()
	parallel(r.Sessions, func(s *ResolveSession) { ResolveSealedOfSession(r, s.Id) })
	t3 := time.Now()
	perfcount.SetPhase("types")
	parallel(files, func(f fileRef) { ResolveTypesOfFile(r, f.session, f.idx) })
	parallel(files, func(f fileRef) { ResolveAnnotationsOfFile(r, f.session, f.idx) })
	t4 := time.Now()
	perfcount.SetPhase("import checks")
	parallel(files, func(f fileRef) {
		if deferred == nil || !deferred(f.session) {
			r.Sink.ReportAll(CheckImports(r, f.session, f.idx))
		} else {
			r.Sink.ReportAll(CheckImportsPart(r, f.session, f.idx, ImportsOfHeaderState))
		}
	})
	t5 := time.Now()
	perfcount.SetPhase("status+body")
	t.Imports, t.Supertypes, t.Sealed, t.Types, t.ImportChecks = t1.Sub(t0), t2.Sub(t1), t3.Sub(t2), t4.Sub(t3), t5.Sub(t4)
	return t
}

// RunHeaderPhasesSequential is the sequential variant (upstream order; conformance runs).
func RunHeaderPhasesSequential(r *Resolver) {
	files := allFiles(r)
	for _, f := range files {
		FileImportsOf(r, f.session, f.idx)
	}
	runGenerationPhaseSequential(r)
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
