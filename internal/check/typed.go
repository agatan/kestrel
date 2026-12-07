package check

// Type resolution for the lint of detekt tasks in detekt's --analysis-mode full (Gradle detekt
// tasks with a classpath, e.g. detektMain): the compilations whose sources the tasks lint are
// resolved once (by the type check, or on their own when it failed), then every file is linted
// with its semantic model. The port of crates/kestrel/src/typed.rs.

import (
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	rsem "github.com/agatan/kestrel/internal/resolve/semantic"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// typedAnalysis is a resolved subset of the project.
type typedAnalysis struct {
	a      *Analysis
	phase  *body.Phase
	byPath map[string]sema.FileId
	// analyzed are the paths of every file of the analysis (also those that failed).
	analyzed map[string]bool
	// header are the header-phase diagnostics by file index (part of the files' compiler
	// diagnostics). The pipelined type check sets a file's slot (setHeader) from the worker
	// that lints it, before linting it.
	header [][]resolver.Diagnostic
	// incomplete by session: the compilation's classpath lacks outputs of compilations that
	// were not exported, so its resolution is not trustworthy.
	incomplete []bool
}

// unavailable is why a file is linted without its semantic model ("": it has one).
type unavailable string

const (
	notInCompilation  unavailable = "not a source of an exported compilation"
	incompleteSession unavailable = "compilation depends on compilations that were not exported"
	internalError     unavailable = "internal resolution error"
)

func newTypedAnalysis(a *Analysis, phase *body.Phase, header []resolver.Diagnostic, failures []body.FileFailure) *typedAnalysis {
	t := &typedAnalysis{a: a, phase: phase, byPath: make(map[string]sema.FileId, len(a.Files)), header: make([][]resolver.Diagnostic, len(a.Files))}
	for _, d := range header {
		t.header[d.File.Idx()] = append(t.header[d.File.Idx()], d)
	}
	t.analyzed = make(map[string]bool, len(a.Files))
	for _, f := range a.Files {
		t.byPath[f.Path] = f.Id
		t.analyzed[f.Path] = true
	}
	for _, f := range failures {
		delete(t.byPath, a.Files[f.File.Idx()].Path)
	}
	t.incomplete = project.IncompleteSessions(a.Project.Sessions)
	return t
}

// resolveTyped loads and resolves the compilations containing files (when the type check
// failed: its resolution is not there to reuse).
func resolveTyped(modelPath string, files map[string]bool, stderr io.Writer) (*typedAnalysis, error) {
	t0 := time.Now()
	model, err := project.LoadModel(modelPath)
	if err != nil {
		return nil, err
	}
	p, err := project.FromModel(model)
	if err != nil {
		return nil, err
	}
	for _, f := range p.Failed {
		fmt.Fprintf(stderr, "warning: %s:%s was not exported by Gradle (no classpath) and is skipped: %s\n", f.Project, f.Task, f.Error)
	}
	roots := make([]bool, len(p.Sessions))
	for i, s := range p.Sessions {
		for _, f := range s.KotlinSources {
			if files[f] {
				roots[i] = true
				break
			}
		}
	}
	restricted, _ := project.RestrictSessions(p, roots)
	// Like the Rust kestrel's TypedAnalysis::resolve: no JDK image is added here.
	a, err := Load(restricted, nil, nil, "")
	if err != nil {
		return nil, err
	}
	tLoad := time.Since(t0)
	t1 := time.Now()
	resolver.RunHeaderPhases(a.Resolver)
	phase := body.CreatePhase(a.Resolver)
	b := body.Run(phase, true)
	header := a.Resolver.Sink.TakeSorted()
	for _, f := range b.Failures {
		msg, _, _ := strings.Cut(fmt.Sprint(f.Value), "\n")
		fmt.Fprintf(stderr, "warning: %s: internal error during resolution, type-resolution rules are skipped: %s\n", a.Files[f.File.Idx()].Path, msg)
	}
	fmt.Fprintf(stderr, "type resolution: %d sessions, %d files; parse+hir+index %v, resolve %v\n", len(restricted.Sessions), len(a.Files), tLoad, time.Since(t1))
	return newTypedAnalysis(a, phase, header, b.Failures), nil
}

// file is the resolved file of path, or why there is none.
func (t *typedAnalysis) file(path string) (sema.FileId, unavailable) {
	f, ok := t.byPath[path]
	if !ok {
		if t.analyzed[path] {
			return 0, internalError
		}
		return 0, notInCompilation
	}
	if t.incomplete[t.a.Files[f.Idx()].Session] {
		return 0, incompleteSession
	}
	return f, ""
}

// setHeader replaces the header-phase diagnostics of f (one goroutine per file).
func (t *typedAnalysis) setHeader(f sema.FileId, ds []resolver.Diagnostic) { t.header[f.Idx()] = ds }

func (t *typedAnalysis) tree(f sema.FileId) *syntax.Tree { return t.a.Files[f.Idx()].Tree }

func (t *typedAnalysis) semantic(f sema.FileId) *rsem.FileSemantic {
	return rsem.New(t.phase, f, t.tree(f), t.header[f.Idx()]).WithSourceTrees(func(id sema.FileId) *syntax.Tree {
		if i := id.Idx(); i >= 0 && i < len(t.a.Files) {
			return t.a.Files[i].Tree
		}
		return nil
	})
}
