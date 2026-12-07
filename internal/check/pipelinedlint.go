package check

import (
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/lint"
	"github.com/agatan/kestrel/internal/sema"
)

// pipelinedLint lints the uncached files of the type-resolution lint groups in the pipelined
// body phase: a body worker lints a file right after its checkers, while the file's resolved
// bodies are fresh, instead of every file after the whole phase. The results are those
// runLint would compute for the same files (the same lintFile, the same semantic model:
// reads of other files' bodies wait for those files), stored by group and file for runLint
// to take. Not used with --fix, where a group lints the text the groups before it rewrote.
type pipelinedLint struct {
	groups []*lintGroup
	// jobs are the uncached files to lint by path: (group, file index) pairs.
	jobs map[string][]lintJob
	// results and errs by group and file index (nil: not linted in the pipeline).
	results [][]*fileLint
	errs    [][]error
	// linted is the file whose semantic model a result used (runLint takes a result only when
	// the final analysis chooses that file too: a failure in another session of the same
	// path, known only at the end, makes it lint the path without one).
	linted [][]sema.FileId
	// idle are the lint workers of each group not in use (a worker's scratch keeps the last
	// file's tree and semantic model: dropped with the plan once the phase is done).
	mu   sync.Mutex
	idle [][]*lint.Worker
}

type lintJob struct{ g, i int }

// newPipelinedLint plans the lint of the files of type-resolution groups without a cached
// result (as runLint selects them: no key, or no cached result under it).
func newPipelinedLint(groups []*lintGroup, keys [][]*Key, cached map[Key]*fileLint) *pipelinedLint {
	pl := &pipelinedLint{groups: groups, jobs: map[string][]lintJob{}, results: make([][]*fileLint, len(groups)),
		errs: make([][]error, len(groups)), linted: make([][]sema.FileId, len(groups)), idle: make([][]*lint.Worker, len(groups))}
	planned := false
	for gi, g := range groups {
		pl.results[gi], pl.errs[gi], pl.linted[gi] = make([]*fileLint, len(g.files)), make([]error, len(g.files)), make([]sema.FileId, len(g.files))
		if !g.typed {
			continue
		}
		for i, f := range g.files {
			if k := keys[gi][i]; k != nil && cached[*k] != nil {
				continue
			}
			pl.jobs[f] = append(pl.jobs[f], lintJob{gi, i})
			planned = true
		}
	}
	if !planned {
		return nil
	}
	return pl
}

// lintFile lints the planned jobs of resolved file f (called once per file of the analyzed
// sessions, after its checkers). A path resolved in several sessions is linted with the
// semantic model of the one typed.file chooses, as runLint does.
func (pl *pipelinedLint) lintFile(typed *typedAnalysis, f sema.FileId) {
	path := typed.a.Files[f.Idx()].Path
	jobs := pl.jobs[path]
	if len(jobs) == 0 {
		return
	}
	if chosen, why := typed.file(path); why != "" || chosen != f {
		return
	}
	s := source{path: path, text: typed.tree(f).Text()}
	// One semantic model for the file's jobs (the groups linting it), released after them.
	if !slices.Contains(s.text, '\r') {
		s.sem = typed.semantic(f)
		defer s.sem.Release()
	}
	for _, j := range jobs {
		w := pl.worker(j.g)
		pl.results[j.g][j.i], pl.errs[j.g][j.i] = lintFile(w, true, typed, s)
		pl.linted[j.g][j.i] = f
		pl.release(j.g, w)
	}
}

func (pl *pipelinedLint) worker(g int) *lint.Worker {
	pl.mu.Lock()
	defer pl.mu.Unlock()
	if n := len(pl.idle[g]); n > 0 {
		w := pl.idle[g][n-1]
		pl.idle[g] = pl.idle[g][:n-1]
		return w
	}
	return pl.groups[g].engine.NewWorker()
}

func (pl *pipelinedLint) release(g int, w *lint.Worker) {
	pl.mu.Lock()
	pl.idle[g] = append(pl.idle[g], w)
	pl.mu.Unlock()
}

// done drops the lint workers (call when the phase is over).
func (pl *pipelinedLint) done() {
	if pl == nil {
		return
	}
	pl.mu.Lock()
	pl.idle = nil
	pl.mu.Unlock()
}

// result is the pipelined result of a file of a group (false: not linted in the pipeline, or
// linted with the semantic model of another file than the final analysis chooses).
func (pl *pipelinedLint) result(g, i int, final *typedAnalysis) (*fileLint, error, bool) {
	if pl == nil || pl.linted[g][i] == 0 {
		return nil, nil, false
	}
	if final == nil {
		return nil, nil, false
	}
	if f, why := final.file(pl.groups[g].files[i]); why != "" || f != pl.linted[g][i] {
		return nil, nil, false
	}
	if err := pl.errs[g][i]; err != nil {
		return nil, err, true
	}
	r := pl.results[g][i]
	return r, nil, r != nil
}
