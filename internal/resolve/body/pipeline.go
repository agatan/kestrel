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
	"sync/atomic"
	"time"

	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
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
	dropFreeArenas()
	t.Status, t.ImplicitTypes, t.BodyResolve = t1.Sub(t0), t2.Sub(t1), t3.Sub(t2)
	slices.SortFunc(t.Failures, func(a, b FileFailure) int { return cmp.Compare(a.File, b.File) })
	return t
}

// File stages of a pipelined body phase (FileBodies.stage).
const (
	stageUntracked uint32 = iota // not a file of the pipelined body phase
	stagePending
	stageRunning
	stageDone
)

type pipelineState struct {
	after func(sema.FileId)
	// implicitLeft counts the files whose IMPLICIT_TYPES has not run; implicitDone is closed when
	// it reaches 0. after (the checkers) reads the implicit types of any file, so it runs only
	// from then on: files resolved before wait in ready.
	implicitLeft atomic.Int64
	implicitDone chan struct{}
	ready        []sema.FileId
	mu           sync.Mutex
	// failures are the files whose resolution panicked.
	failures []FileFailure
	// crit records the critical path (KESTREL_PERF_COUNTERS; nil otherwise).
	crit *critPath
}

// RunPipelined is RunFor (parallel) where one worker runs IMPLICIT_TYPES and BODY_RESOLVE of a
// file and then after on it, while other files are still being resolved: after may read the
// resolved bodies of other files, through AwaitFile first. beforeBody runs between STATUS and
// the rest. after runs once for every file of a selected session, also for a file whose
// resolution failed (see Timings.Failures).
func RunPipelined(p *Phase, body func(sema.SessionId) bool, beforeBody func(), after func(sema.FileId)) Timings {
	var t Timings
	t0 := time.Now()
	resolver.RunStatusPhase(p.R)
	t.Status = time.Since(t0)
	beforeBody()
	t2 := time.Now()
	// IMPLICIT_TYPES and BODY_RESOLVE run per file on one worker, without a barrier between
	// them: implicit types of other files are computed on demand (ReturnType), as within the
	// IMPLICIT_TYPES phase itself.
	files := allFiles(p.R)
	for _, f := range files {
		fb := p.fileBodies(p.fileId(f))
		fb.done = make(chan struct{})
		fb.body = body(f.session)
		fb.stage.Store(stagePending)
	}
	pl := &pipelineState{after: after, implicitDone: make(chan struct{})}
	pl.implicitLeft.Store(int64(len(files)))
	if len(files) == 0 {
		close(pl.implicitDone)
	}
	if !p.pipeline.CompareAndSwap(nil, pl) {
		panic("body: nested RunPipelined")
	}
	var next atomic.Int64
	var wg sync.WaitGroup
	var crit *critPath
	if perfcount.On {
		crit = &critPath{start: perfcount.Now()}
		pl.crit = crit
	}
	for range min(runtime.GOMAXPROCS(0), max(len(files), 1)) {
		wg.Go(func() {
			var log *[]critWork
			if crit != nil {
				log = crit.worker()
			}
			runAfter := func(f sema.FileId) {
				if log == nil {
					after(f)
					return
				}
				start := perfcount.Now()
				after(f)
				*log = append(*log, critWork{file: f, start: start, end: perfcount.Now()})
			}
			for {
				if f, ok := pl.popAhead(); ok {
					runAfter(f)
					continue
				}
				i := next.Add(1) - 1
				if i >= int64(len(files)) {
					// Every file is claimed: the implicit types are all done once the claims
					// finish, then the checkers waiting in ready run. A file resolved ahead by
					// this worker's last after is queued before popAhead runs again: the loop
					// only ends with none left.
					if crit != nil {
						start := perfcount.Now()
						<-pl.implicitDone
						crit.implicitWait.Add(perfcount.Now() - start)
					} else {
						<-pl.implicitDone
					}
					if f, ok := pl.popAhead(); ok {
						runAfter(f)
						continue
					}
					return
				}
				id := p.fileId(files[i])
				fb := p.fileBodies(id)
				if !fb.stage.CompareAndSwap(stagePending, stageRunning) {
					continue // resolved ahead; after runs where it was resolved
				}
				if log == nil {
					p.resolvePipelined(pl, files[i])
					continue
				}
				start := perfcount.Now()
				p.resolvePipelined(pl, files[i])
				*log = append(*log, critWork{file: id, resolve: true, start: start, end: perfcount.Now()})
			}
		})
	}
	wg.Wait()
	if crit != nil {
		crit.end = perfcount.Now()
		lastCritPath.Store(crit)
	}
	dropFreeArenas()
	p.pipeline.Store(nil)
	t.Failures = pl.failures
	slices.SortFunc(t.Failures, func(a, b FileFailure) int { return cmp.Compare(a.File, b.File) })
	t.BodyResolve = time.Since(t2)
	return t
}

func (p *Phase) fileId(f fileRef) sema.FileId { return p.R.Session(f.session).File(f.idx).Id }

// resolvePipelined runs IMPLICIT_TYPES and, for a file of a selected session, BODY_RESOLVE.
func (p *Phase) resolvePipelined(pl *pipelineState, f fileRef) {
	fb := p.fileBodies(p.fileId(f))
	x := resolveFileGuarded(p, f, true)
	if pl.implicitLeft.Add(-1) == 0 {
		close(pl.implicitDone)
	}
	if x == nil && fb.body {
		x = resolveFileGuarded(p, f, false)
		if pl.crit != nil && x == nil {
			countStraightLine(p.R.Session(f.session).File(f.idx))
		}
	}
	pl.mu.Lock()
	if x != nil {
		pl.failures = append(pl.failures, *x)
	}
	pl.mu.Unlock()
	fb.failed = x != nil
	// Done before its consumers can see it: after (and TryEvict) find the file done.
	fb.stage.Store(stageDone)
	close(fb.done)
	if fb.body {
		pl.mu.Lock()
		pl.ready = append(pl.ready, p.fileId(f))
		pl.mu.Unlock()
	}
}

// popAhead is a resolved file whose checkers have not run, once every implicit type is done.
func (pl *pipelineState) popAhead() (sema.FileId, bool) {
	select {
	case <-pl.implicitDone:
	default:
		return 0, false
	}
	pl.mu.Lock()
	defer pl.mu.Unlock()
	n := len(pl.ready)
	if n == 0 {
		return 0, false
	}
	f := pl.ready[n-1]
	pl.ready = pl.ready[:n-1]
	return f, true
}

// FileFailed reports whether the resolution of file panicked in the pipelined body phase that is
// running (known once the file's resolution ended: in RunPipelined's after for the file).
func (p *Phase) FileFailed(file sema.FileId) bool {
	pl := p.pipeline.Load()
	if pl == nil {
		return false
	}
	pl.mu.Lock()
	defer pl.mu.Unlock()
	for _, f := range pl.failures {
		if f.File == file {
			return true
		}
	}
	return false
}

// AwaitFile makes sure the bodies of file are resolved before they are read by a consumer of a
// pipelined body phase (RunPipelined's after): a file not started yet is resolved on the
// caller's goroutine, one being resolved is waited for. Body resolution never waits for a
// consumer, so this cannot deadlock. Outside RunPipelined, or for a file the phase does not
// resolve, it does nothing.
func (p *Phase) AwaitFile(file sema.FileId) {
	pl := p.pipeline.Load()
	if pl == nil {
		return
	}
	fb := p.fileBodies(file)
	switch fb.stage.Load() {
	case stageUntracked, stageDone:
		return
	case stagePending:
		if fb.stage.CompareAndSwap(stagePending, stageRunning) {
			session, idx := p.R.FileLoc(file)
			p.resolvePipelined(pl, fileRef{session: session, idx: idx})
			return
		}
	}
	if c := pl.crit; c != nil {
		start := perfcount.Now()
		<-fb.done
		c.awaits.Add(1)
		c.awaitNanos.Add(perfcount.Now() - start)
		return
	}
	<-fb.done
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
