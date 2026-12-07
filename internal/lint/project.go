package lint

// Two-phase (project) rules: a rule collects facts from every file it lints (Fact, cached with
// the file's lint result by `kestrel check`), and once every file is collected, Engine.Finish
// hands all facts of the rule to its finish phase, which reports findings anchored at facts.
// See docs/CUSTOM_RULES.md (two-phase rules).

import (
	"cmp"
	"encoding/json"
	"fmt"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/syntax"
)

// Fact is an entry a two-phase rule emitted while collecting one file, with the resolved
// location of its anchor node. Facts depend only on the file and the rule's settings, so they
// are cached with the file's issues.
type Fact struct {
	Rule, RuleSet string
	Key           string
	// Data is the emitted value as JSON.
	Data string
	Path string
	// Start and End are the byte range of the anchor.
	Start, End                       uint32
	Line, Column, EndLine, EndColumn uint32
	// Signature is the anchor's detekt signature (Engine.Signatures), for findings anchored here.
	Signature string `json:",omitempty"`
	// Suppressed: findings anchored here are dropped (@Suppress, ignoreAnnotated or
	// ignoreFunction on the anchor or around it).
	Suppressed bool `json:",omitempty"`
}

// emittedFact is a fact as a rule emits it during Check.
type emittedFact struct {
	anchor    syntax.NodeID
	key, data string
}

// projectRule is a two-phase rule: Check collects facts (FileContext.emitFact), finish reports.
type projectRule interface {
	Rule
	// finish runs over the rule's index (entries as a JSON array of IndexEntry, sorted by file
	// and offset); report anchors a finding at entries[i].
	finish(entries string, report func(i int, message string) error) error
}

// IndexEntry is an index entry as the finish phase of a script rule reads it.
type IndexEntry struct {
	Key  string          `json:"key"`
	Data json.RawMessage `json:"data"`
	// File is the path relative to the base (the path as given outside of it).
	File  string    `json:"file"`
	Range [2]uint32 `json:"range"`
	Line  uint32    `json:"line"`
	Col   uint32    `json:"col"`
	// Module is the file's module (Engine.moduleOf: Engine.Modules, else its build directory
	// under the base; "" for files directly in the base or outside of it).
	Module string `json:"module"`
}

// Finish runs the finish phase of each two-phase rule once, over the facts of every linted file
// (possibly none). The facts may come in any order: they are sorted by path and offset first, so
// the findings do not depend on the order or concurrency of the collection. Findings anchored at
// suppressed facts are dropped.
func (e *Engine) Finish(facts []Fact) ([]Issue, error) {
	sorted := slices.Clone(facts)
	// Stable: facts at one offset of a file keep their emission order.
	slices.SortStableFunc(sorted, func(a, b Fact) int {
		if c := strings.Compare(a.Path, b.Path); c != 0 {
			return c
		}
		return cmp.Compare(a.Start, b.Start)
	})
	var issues []Issue
	for i := range e.rules {
		r := &e.rules[i]
		pr, ok := r.rule.(projectRule)
		if !ok {
			continue
		}
		var own []Fact
		entries := make([]IndexEntry, 0)
		for _, f := range sorted {
			if f.Rule != r.meta.ID || f.RuleSet != r.meta.RuleSet {
				continue
			}
			own = append(own, f)
			entries = append(entries, IndexEntry{
				Key: f.Key, Data: json.RawMessage(f.Data), File: e.fileOf(f.Path), Range: [2]uint32{f.Start, f.End},
				Line: f.Line, Col: f.Column, Module: e.moduleOf(f.Path),
			})
		}
		js, err := json.Marshal(entries)
		if err != nil {
			return nil, err
		}
		err = pr.finish(string(js), func(i int, message string) error {
			if i < 0 || i >= len(own) {
				return fmt.Errorf("entry %d is not in the index of %d entries", i, len(own))
			}
			f := &own[i]
			if f.Suppressed {
				return nil
			}
			issues = append(issues, Issue{
				Rule: r.meta.ID, RuleSet: r.meta.RuleSet, Path: f.Path, Start: f.Start,
				Line: f.Line, Column: f.Column, EndLine: f.EndLine, EndColumn: f.EndColumn,
				Message: message, Severity: r.severity, Signature: f.Signature,
			})
			return nil
		})
		if err != nil {
			return nil, fmt.Errorf("script rule %s: %w", r.meta.ID, err)
		}
	}
	return issues, nil
}

// fileOf is path relative to the base, `/`-separated (path itself outside of it).
func (e *Engine) fileOf(path string) string {
	rel, ok := e.underBase(path)
	if !ok {
		return path
	}
	return rel
}

// underBase is path relative to the base (both made absolute and clean; ok false without a
// base, or for the base itself and paths outside of it, `..` escapes included).
func (e *Engine) underBase(file string) (string, bool) {
	if e.base == "" {
		return "", false
	}
	base, err := filepath.Abs(e.base)
	if err != nil {
		return "", false
	}
	abs, err := filepath.Abs(file)
	if err != nil {
		return "", false
	}
	if rel, ok := relUnder(base, abs); ok {
		return rel, true
	}
	// The CLI's base has its symlinks resolved, a relative path is made absolute through the
	// working directory as the shell spells it (/var vs /private/var on macOS).
	if real, err := filepath.EvalSymlinks(abs); err == nil && real != abs {
		return relUnder(base, real)
	}
	return "", false
}

func relUnder(base, abs string) (string, bool) {
	rel, err := filepath.Rel(base, abs)
	if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", false
	}
	return filepath.ToSlash(rel), true
}

// moduleOf is the module of a linted file: Engine.Modules, else (kestrel lint, no Gradle model)
// the nearest directory under the base, below it, with a build file (build.gradle.kts,
// build.gradle, pom.xml), else the directory holding the file's `src` directory, else the
// file's top-level directory ("" directly in the base or outside of it). Paths are relative
// to the base, `/`-separated.
func (e *Engine) moduleOf(file string) string {
	if m, ok := e.Modules[file]; ok {
		return m
	}
	rel, ok := e.underBase(file)
	if !ok {
		return ""
	}
	dir := path.Dir(rel)
	if dir == "." {
		return ""
	}
	if m := e.buildModuleOf(dir); m != "" {
		return m
	}
	parts := strings.Split(dir, "/")
	if i := slices.Index(parts, "src"); i > 0 {
		return strings.Join(parts[:i], "/")
	}
	return parts[0]
}

// buildModuleOf is the nearest of dir and its parents below the base that has a build file
// ("": none), cached per directory: one lookup per directory of the linted files.
func (e *Engine) buildModuleOf(dir string) string {
	if dir == "." {
		return ""
	}
	e.moduleDirsMu.Lock()
	m, ok := e.moduleDirs[dir]
	e.moduleDirsMu.Unlock()
	if ok {
		return m
	}
	m = e.buildModuleOf(path.Dir(dir))
	for _, name := range []string{"build.gradle.kts", "build.gradle", "pom.xml"} {
		if info, err := os.Stat(filepath.Join(e.base, filepath.FromSlash(dir), name)); err == nil && info.Mode().IsRegular() {
			m = dir
			break
		}
	}
	e.moduleDirsMu.Lock()
	if e.moduleDirs == nil {
		e.moduleDirs = map[string]string{}
	}
	e.moduleDirs[dir] = m
	e.moduleDirsMu.Unlock()
	return m
}
