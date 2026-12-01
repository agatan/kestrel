package checkers

// The end of the checker stage: port of finish_file / check_files of
// crates/ktrs_resolve/src/checkers/mod.rs.

import (
	"cmp"
	"fmt"
	"runtime"
	"runtime/debug"
	"slices"
	"sync"

	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// FinishFile is the final diagnostics of a file from all phases: effective severity
// (-Xwarning-level), @Suppress (with ERROR_SUPPRESSION warnings), sorted. Every reportOn is
// kept, like FIR's diagnostic collector (repeated messages are merged when printed, as by
// kotlinc's message collector).
func FinishFile(in FileInput, ds []resolver.Diagnostic) []resolver.Diagnostic {
	settings := in.Settings
	if settings == nil {
		settings = DefaultDiagnosticSettings
	}
	file := in.R.Session(in.Session).File(in.FileIdx).Id
	reporter := &Reporter{File: file}
	suppressions := CollectSuppressions(in.R, in.Session, in.FileIdx, in.Tree, in.Bodies, settings, reporter)
	ds = append(ds, reporter.Diagnostics...)
	// Checker arguments carry renderings of call resolution (ConventionCallError, ...).
	resolver.ExpandDeferredArgs(in.R, ds)
	// Diagnostics of other phases carry their factory's default severity.
	ds = slices.DeleteFunc(ds, func(d resolver.Diagnostic) bool {
		f, ok := resolver.FindFactory(d.Factory)
		if !ok {
			return false
		}
		_, enabled := settings.EffectiveSeverity(f)
		return !enabled
	})
	for i := range ds {
		if f, ok := resolver.FindFactory(ds[i].Factory); ok {
			ds[i].Severity, _ = settings.EffectiveSeverity(f)
		}
	}
	ds = suppressions.Retain(in.Tree, ds)
	slices.SortStableFunc(ds, CompareDiagnostics)
	return ds
}

// CompareDiagnostics orders diagnostics by (file, node, factory, arguments, positioning).
func CompareDiagnostics(a, b resolver.Diagnostic) int {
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
	if c := cmp.Compare(a.Positioning.Kind, b.Positioning.Kind); c != 0 {
		return c
	}
	if c := cmp.Compare(a.Positioning.N, b.Positioning.N); c != 0 {
		return c
	}
	return cmp.Compare(a.Positioning.Strategy, b.Positioning.Strategy)
}

// CheckFiles is the checker stage of an analysis resolved through BODY_RESOLVE: it runs the JVM
// checkers on every file of files (in parallel) and finishes all diagnostics of each file (ds
// holds those of the previous phases). Diagnostics of other files are returned unchanged.
//
// Concurrency contract: tree and settings are called from up to GOMAXPROCS goroutines at once,
// so they must be safe for concurrent use; the trees and settings they return are only read
// and must not change until CheckFiles returns. The result does not depend on the number of
// goroutines (TestCheckFilesParallelMatchesSequential).
func CheckFiles(phase *body.Phase, tree func(sema.FileId) *syntax.Tree, files []sema.FileId, settings func(sema.SessionId) *DiagnosticSettings, ds []resolver.Diagnostic) []resolver.Diagnostic {
	return finishFiles(phase, tree, files, settings, ds, true)
}

// FinishFiles is CheckFiles without running the checkers: only effective severities and
// @Suppress are applied to the given diagnostics.
func FinishFiles(phase *body.Phase, tree func(sema.FileId) *syntax.Tree, files []sema.FileId, settings func(sema.SessionId) *DiagnosticSettings, ds []resolver.Diagnostic) []resolver.Diagnostic {
	return finishFiles(phase, tree, files, settings, ds, false)
}

func finishFiles(phase *body.Phase, tree func(sema.FileId) *syntax.Tree, files []sema.FileId, settings func(sema.SessionId) *DiagnosticSettings, ds []resolver.Diagnostic, runCheckers bool) []resolver.Diagnostic {
	index := make(map[sema.FileId]int, len(files))
	for i, f := range files {
		index[f] = i
	}
	perFile := make([][]resolver.Diagnostic, len(files))
	var others []resolver.Diagnostic
	for _, d := range ds {
		if i, ok := index[d.File]; ok {
			perFile[i] = append(perFile[i], d)
		} else {
			others = append(others, d)
		}
	}
	var wg sync.WaitGroup
	next := make(chan int)
	var mu sync.Mutex
	var failure any
	for w := 0; w < runtime.GOMAXPROCS(0); w++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := range next {
				func() {
					defer func() {
						if v := recover(); v != nil {
							mu.Lock()
							if failure == nil {
								// The goroutine's stack is kept with the value (the re-raise
								// happens on another stack).
								failure = fmt.Sprintf("%v\n%s", v, debug.Stack())
							}
							mu.Unlock()
						}
					}()
					f := files[i]
					session, fileIdx := phase.R.FileLoc(f)
					in := FileInput{R: phase.R, Session: session, FileIdx: fileIdx, Tree: tree(f), Bodies: PhaseBodies{phase, f}, Settings: settings(session)}
					if runCheckers {
						perFile[i] = append(perFile[i], CheckFileSettingsIndependent(phase, in)...)
					}
					perFile[i] = FinishFile(in, perFile[i])
				}()
			}
		}()
	}
	// Largest files first (as the body phase schedules them): a big file started last would
	// leave the other workers idle at the end of the phase; the order changes no result.
	order := make([]int, len(files))
	size := make([]int, len(files))
	for i, f := range files {
		order[i] = i
		session, fileIdx := phase.R.FileLoc(f)
		for _, b := range phase.R.Session(session).Sources.Files[fileIdx].Bodies {
			size[i] += len(b.Exprs)
		}
	}
	slices.SortStableFunc(order, func(a, b int) int { return cmp.Compare(size[b], size[a]) })
	for _, i := range order {
		next <- i
	}
	close(next)
	wg.Wait()
	if failure != nil {
		// A checker crash is an internal error of the analysis: re-raised, never dropped.
		panic(failure)
	}
	for _, p := range perFile {
		others = append(others, p...)
	}
	return others
}
