package check

import (
	"slices"
	"sync"

	"github.com/agatan/ktrs/internal/lint"
	"github.com/agatan/ktrs/internal/sema"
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
	workers []sync.Pool
}

type lintJob struct{ g, i int }

// newPipelinedLint plans the lint of the files of type-resolution groups without a cached
// result (as runLint selects them: no key, or no cached result under it).
func newPipelinedLint(groups []*lintGroup, keys [][]*Key, cached map[Key]*fileLint) *pipelinedLint {
	pl := &pipelinedLint{groups: groups, jobs: map[string][]lintJob{}, results: make([][]*fileLint, len(groups)),
		errs: make([][]error, len(groups)), workers: make([]sync.Pool, len(groups))}
	planned := false
	for gi, g := range groups {
		pl.results[gi], pl.errs[gi] = make([]*fileLint, len(g.files)), make([]error, len(g.files))
		if !g.typed {
			continue
		}
		engine := g.engine
		pl.workers[gi].New = func() any { return engine.NewWorker() }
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
		w := pl.workers[j.g].Get().(*lint.Worker)
		pl.results[j.g][j.i], pl.errs[j.g][j.i] = lintFile(w, true, typed, s)
		pl.workers[j.g].Put(w)
	}
}

// result is the pipelined result of a file of a group (false: not linted in the pipeline).
func (pl *pipelinedLint) result(g, i int) (*fileLint, error, bool) {
	if pl == nil {
		return nil, nil, false
	}
	if err := pl.errs[g][i]; err != nil {
		return nil, err, true
	}
	r := pl.results[g][i]
	return r, nil, r != nil
}
