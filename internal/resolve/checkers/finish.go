package checkers

// The end of the checker stage: port of finish_file / check_files of
// crates/kestrel_resolve/src/checkers/mod.rs.

import (
	"cmp"
	"fmt"
	"runtime"
	"runtime/debug"
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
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
	c := newFileChecks(phase, tree, files, settings, ds, runCheckers)
	var wg sync.WaitGroup
	next := make(chan int)
	for w := 0; w < runtime.GOMAXPROCS(0); w++ {
		wg.Go(func() {
			for i := range next {
				c.check(i, false)
			}
		})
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
	return c.result()
}

// FilePipeline is CheckFiles one file at a time, for a pipelined body phase
// (body.RunPipelined): Check(f) runs as soon as the bodies of f are resolved.
type FilePipeline struct{ c *fileChecks }

// NewFilePipeline prepares the checks of files with the diagnostics ds reported before the body
// phase (the header phases): Check adds those of the file's resolved bodies.
func NewFilePipeline(phase *body.Phase, tree func(sema.FileId) *syntax.Tree, files []sema.FileId, settings func(sema.SessionId) *DiagnosticSettings, ds []resolver.Diagnostic) *FilePipeline {
	return &FilePipeline{newFileChecks(phase, tree, files, settings, ds, true)}
}

// Check checks file f (one of the pipeline's files, once); safe for concurrent use with other
// files.
func (fp *FilePipeline) Check(f sema.FileId) {
	i, ok := fp.c.index[f]
	if !ok {
		panic(fmt.Sprintf("checkers: file %v is not part of the pipeline", f))
	}
	fp.c.check(i, true)
}

// CheckWithHeader is Check with header as the file's diagnostics of the header phases, in
// place of those NewFilePipeline was given (the caller adds diagnostics it ran for the file
// itself, sorted with resolver.SortDiagnostics).
func (fp *FilePipeline) CheckWithHeader(f sema.FileId, header []resolver.Diagnostic) {
	i, ok := fp.c.index[f]
	if !ok {
		panic(fmt.Sprintf("checkers: file %v is not part of the pipeline", f))
	}
	fp.c.perFile[i] = header
	fp.c.check(i, true)
}

// HeaderOf is the file's diagnostics of the header phases NewFilePipeline was given (before
// its Check).
func (fp *FilePipeline) HeaderOf(f sema.FileId) []resolver.Diagnostic {
	i, ok := fp.c.index[f]
	if !ok {
		panic(fmt.Sprintf("checkers: file %v is not part of the pipeline", f))
	}
	return fp.c.perFile[i]
}

// Result is what CheckFiles returns, once every file was checked; a checker crash is re-raised.
func (fp *FilePipeline) Result() []resolver.Diagnostic { return fp.c.result() }

// fileChecks are the per-file diagnostics of finishFiles and FilePipeline.
type fileChecks struct {
	phase       *body.Phase
	tree        func(sema.FileId) *syntax.Tree
	settings    func(sema.SessionId) *DiagnosticSettings
	files       []sema.FileId
	index       map[sema.FileId]int
	runCheckers bool
	perFile     [][]resolver.Diagnostic
	others      []resolver.Diagnostic
	mu          sync.Mutex
	failure     any
}

func newFileChecks(phase *body.Phase, tree func(sema.FileId) *syntax.Tree, files []sema.FileId, settings func(sema.SessionId) *DiagnosticSettings, ds []resolver.Diagnostic, runCheckers bool) *fileChecks {
	c := &fileChecks{phase: phase, tree: tree, settings: settings, files: files, index: make(map[sema.FileId]int, len(files)),
		runCheckers: runCheckers, perFile: make([][]resolver.Diagnostic, len(files))}
	for i, f := range files {
		c.index[f] = i
	}
	for _, d := range ds {
		if i, ok := c.index[d.File]; ok {
			c.perFile[i] = append(c.perFile[i], d)
		} else {
			c.others = append(c.others, d)
		}
	}
	return c
}

// check finishes file i; withBodies first adds the diagnostics of its resolved bodies (they
// follow the file's other diagnostics, as in the sorted list of CheckFiles' callers).
func (c *fileChecks) check(i int, withBodies bool) {
	defer func() {
		if v := recover(); v != nil {
			c.mu.Lock()
			if c.failure == nil {
				// The goroutine's stack is kept with the value (the re-raise happens on another
				// stack).
				c.failure = fmt.Sprintf("%v\n%s", v, debug.Stack())
			}
			c.mu.Unlock()
		}
	}()
	f := c.files[i]
	if withBodies {
		c.perFile[i] = append(c.perFile[i], body.CollectDiagnostics(c.phase, []sema.FileId{f})...)
	}
	session, fileIdx := c.phase.R.FileLoc(f)
	in := FileInput{R: c.phase.R, Session: session, FileIdx: fileIdx, Tree: c.tree(f), Bodies: PhaseBodies{c.phase, f}, Settings: c.settings(session)}
	if c.runCheckers {
		c.perFile[i] = append(c.perFile[i], CheckFileSettingsIndependent(c.phase, in)...)
	}
	c.perFile[i] = FinishFile(in, c.perFile[i])
}

func (c *fileChecks) result() []resolver.Diagnostic {
	if c.failure != nil {
		// A checker crash is an internal error of the analysis: re-raised, never dropped.
		panic(c.failure)
	}
	out := c.others
	for _, p := range c.perFile {
		out = append(out, p...)
	}
	return out
}
