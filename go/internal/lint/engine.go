package lint

import (
	"bytes"
	"fmt"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// Severity of an issue (detekt computeSeverity).
type Severity uint8

const (
	SeverityError Severity = iota
	SeverityWarning
	SeverityInfo
)

func parseSeverity(s string) Severity {
	switch strings.ToLower(s) {
	case "warning":
		return SeverityWarning
	case "info":
		return SeverityInfo
	}
	return SeverityError
}

func (s Severity) String() string {
	switch s {
	case SeverityWarning:
		return "warning"
	case SeverityInfo:
		return "info"
	}
	return "error"
}

// Issue is a reported finding with its resolved location.
type Issue struct {
	Rule, RuleSet string
	Path          string
	// Start is the byte offset of the finding (the sort key).
	Start                            uint32
	Line, Column, EndLine, EndColumn uint32
	Message                          string
	Edits                            []Edit
	Severity                         Severity
	// AutoCorrected: suppressed with reason "Auto correct" (does not fail the build).
	AutoCorrected bool
}

type pathFilter struct{ includes, excludes []*Glob }

func (f *pathFilter) ignored(rel string) bool {
	included := len(f.includes) == 0
	for _, g := range f.includes {
		if g.Matches(rel) {
			included = true
			break
		}
	}
	for _, g := range f.excludes {
		if g.Matches(rel) {
			return true
		}
	}
	return !included
}

// pathFilters are the distinct includes/excludes of an engine's rules and rule sets.
type pathFilters struct {
	filters []pathFilter
	index   map[string]int
}

// of is the filter of a rule or rule set config (-1: none).
func (p *pathFilters) of(c *Config) (int, error) {
	inc, exc := c.StringList("includes", nil), c.StringList("excludes", nil)
	if len(inc) == 0 && len(exc) == 0 {
		return -1, nil
	}
	key := strings.Join(inc, "\x00") + "\x01" + strings.Join(exc, "\x00")
	if i, ok := p.index[key]; ok {
		return i, nil
	}
	var f pathFilter
	for _, list := range []struct {
		patterns []string
		dst      *[]*Glob
	}{{inc, &f.includes}, {exc, &f.excludes}} {
		for _, pattern := range list.patterns {
			g, err := NewGlob(pattern)
			if err != nil {
				return 0, err
			}
			*list.dst = append(*list.dst, g)
		}
	}
	if p.index == nil {
		p.index = map[string]int{}
	}
	p.filters = append(p.filters, f)
	p.index[key] = len(p.filters) - 1
	return len(p.filters) - 1, nil
}

type configuredRule struct {
	meta              *RuleMeta
	rule              Rule
	filter, setFilter int
	severity          Severity
	aliases           []string
	// autocorrect: the rule's autoCorrect (default false), not disabled by its rule set.
	autocorrect bool
}

// Engine runs the configured rules over files (detekt's Analyzer).
type Engine struct {
	rules   []configuredRule
	filters pathFilters
	base    string
	// Autocorrect: produce the edits of correctable findings (--auto-correct).
	Autocorrect bool
	// ParserRustOracleCompat parses with syntax.Parser.RustOracleCompat: the Rust ktrs's known
	// parser deviations from kotlinc (error recovery), for the differential lint tests only.
	ParserRustOracleCompat bool
	// Unsupported lists the active rules and configuration features of the Rust port that the
	// Go port does not implement yet: their findings are missing from the results.
	Unsupported []string
}

// NewEngine instantiates the active rules of providers (detekt RuleDescriptor.getRules: a
// rule runs if its rule set is active and the rule's `active` is true). Rules that need types
// do not run (detekt's --analysis-mode light).
func NewEngine(providers []Provider, config *Config, base string) (*Engine, error) {
	e := &Engine{base: base}
	for i := range providers {
		p := &providers[i]
		if p.Meta.RequiresTypes {
			continue
		}
		setCfg := config.Sub(p.Meta.RuleSet)
		if !setCfg.Bool("active", true) {
			continue
		}
		cfg := setCfg.Sub(p.Meta.ID)
		if !cfg.Bool("active", p.Meta.ActiveByDefault) {
			continue
		}
		if p.Create == nil {
			e.Unsupported = append(e.Unsupported, p.Meta.RuleSet+">"+p.Meta.ID)
			continue
		}
		meta := &p.Meta
		rule, err := p.Create(meta, cfg)
		if err != nil {
			return nil, err
		}
		r := configuredRule{meta: meta, rule: rule}
		if r.filter, err = e.filters.of(cfg); err != nil {
			return nil, err
		}
		if r.setFilter, err = e.filters.of(setCfg); err != nil {
			return nil, err
		}
		r.severity = parseSeverity(cfg.String("severity", setCfg.String("severity", "error")))
		r.aliases = cfg.StringList("aliases", nil)
		r.autocorrect = cfg.Bool("autoCorrect", false) && setCfg.Bool("autoCorrect", true)
		// detekt's AnnotationSuppressor and FunctionSuppressor are not ported yet.
		for _, key := range []string{"ignoreAnnotated", "ignoreFunction"} {
			if len(cfg.StringList(key, nil)) > 0 {
				e.Unsupported = append(e.Unsupported, p.Meta.RuleSet+">"+p.Meta.ID+">"+key)
			}
		}
		e.rules = append(e.rules, r)
	}
	return e, nil
}

func (e *Engine) RuleCount() int { return len(e.rules) }

func (e *Engine) relative(path string) string {
	rel := path
	if r, ok := strings.CutPrefix(path, e.base); ok {
		rel = strings.TrimLeft(r, "/")
	}
	return "./" + rel
}

// scratch is the reusable per-worker state of linting files one after the other.
type scratch struct {
	parser  syntax.Parser
	tree    syntax.Tree
	kinds   KindIndex
	lines   LineIndex
	ignored []bool
	ctx     FileContext
}

// Lint lints one parsed file.
func (e *Engine) Lint(path string, tree *syntax.Tree) []Issue {
	return e.lint(new(scratch), path, tree)
}

func (e *Engine) lint(s *scratch, path string, tree *syntax.Tree) []Issue {
	rel := e.relative(path)
	text := tree.Text()
	s.kinds.build(tree)
	kinds := &s.kinds
	suppressions := BuildSuppressions(tree, kinds)
	ctx := &s.ctx
	*ctx = FileContext{Path: path, RelPath: rel, Tree: tree, kinds: kinds, findings: ctx.findings[:0], kdocs: ctx.kdocs, lineBuf: ctx.lineBuf, kdocArena: ctx.kdocArena[:0], leafBuf: ctx.leafBuf[:0], longestLine: -1}
	clear(ctx.kdocs)
	ignored := s.ignored[:0]
	for i := range e.filters.filters {
		ignored = append(ignored, e.filters.filters[i].ignored(rel))
	}
	s.ignored = ignored
	linesBuilt := false
	var issues []Issue
	for i := range e.rules {
		r := &e.rules[i]
		if (r.setFilter >= 0 && ignored[r.setFilter]) || (r.filter >= 0 && ignored[r.filter]) {
			continue
		}
		if suppressions.IsSuppressed(tree, syntax.RootNode, r.meta.ID, r.meta.RuleSet, r.aliases) {
			continue
		}
		ctx.current = r.meta
		// --auto-correct off wraps the config in detekt's DisabledAutoCorrectConfig.
		ctx.Autocorrect = e.Autocorrect && r.autocorrect
		ctx.findings = ctx.findings[:0]
		r.rule.Check(ctx)
		for _, f := range ctx.findings {
			if suppressions.IsSuppressed(tree, f.Element, r.meta.ID, r.meta.RuleSet, r.aliases) {
				continue
			}
			if !linesBuilt {
				s.lines.build(text)
				linesBuilt = true
			}
			line, col := s.lines.LineCol(text, f.Start)
			endLine, endCol := s.lines.LineCol(text, f.End)
			issues = append(issues, Issue{
				Rule: r.meta.ID, RuleSet: r.meta.RuleSet, Path: path, Start: f.Start,
				Line: line, Column: col, EndLine: endLine, EndColumn: endCol,
				Message: f.Message, Edits: f.Edits, Severity: r.severity,
				// KtlintRule.emitFinding: correctable findings of an autocorrecting rule carry
				// the suppress reason "Auto correct".
				AutoCorrected: f.Correctable && ctx.Autocorrect,
			})
		}
	}
	return issues
}

// Source is a file to lint.
type Source struct {
	Path string
	Text []byte
}

// LintFiles parses and lints files in parallel; issues are sorted by (path, offset, rule).
func (e *Engine) LintFiles(files []Source) ([]Issue, error) {
	results := make([][]Issue, len(files))
	errs := make([]error, len(files))
	var next atomic.Int64
	var wg sync.WaitGroup
	for range min(runtime.GOMAXPROCS(0), max(len(files), 1)) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			s := new(scratch)
			s.parser.RustOracleCompat = e.ParserRustOracleCompat
			for {
				n := int(next.Add(1) - 1)
				if n >= len(files) {
					return
				}
				f := files[n]
				// The tree is reused: issues keep no reference to it (messages are copies or
				// slices of the source text).
				if err := s.parser.ParseInto(&s.tree, NormalizeLineSeparators(f.Text), syntax.EntryFor(f.Path)); err != nil {
					errs[n] = fmt.Errorf("%s: %w", f.Path, err)
					continue
				}
				results[n] = e.lint(s, f.Path, &s.tree)
			}
		}()
	}
	wg.Wait()
	var issues []Issue
	for n := range files {
		if errs[n] != nil {
			return nil, errs[n]
		}
		issues = append(issues, results[n]...)
	}
	slices.SortStableFunc(issues, func(a, b Issue) int {
		if c := strings.Compare(a.Path, b.Path); c != 0 {
			return c
		}
		if a.Start != b.Start {
			if a.Start < b.Start {
				return -1
			}
			return 1
		}
		return strings.Compare(a.Rule, b.Rule)
	})
	return issues, nil
}

// NormalizeLineSeparators converts \r\n and \r to \n: detekt analyzes the PSI text, which
// IntelliJ loads with normalized separators.
func NormalizeLineSeparators(text []byte) []byte {
	if bytes.IndexByte(text, '\r') < 0 {
		return text
	}
	return bytes.ReplaceAll(bytes.ReplaceAll(text, []byte("\r\n"), []byte("\n")), []byte("\r"), []byte("\n"))
}

// ApplyEdits applies the autocorrect edits of one file's issues to its normalized text in
// offset order, skipping an edit that overlaps an applied one (nil: nothing changes).
func ApplyEdits(normalized []byte, issues []*Issue) []byte {
	var edits []Edit
	for _, i := range issues {
		edits = append(edits, i.Edits...)
	}
	if len(edits) == 0 {
		return nil
	}
	slices.SortStableFunc(edits, func(a, b Edit) int {
		if a.Start != b.Start {
			return int(a.Start) - int(b.Start)
		}
		return int(a.End) - int(b.End)
	})
	var out []byte
	pos := uint32(0)
	for _, e := range edits {
		if e.Start < pos {
			continue
		}
		out = append(out, normalized[pos:e.Start]...)
		out = append(out, e.Replacement...)
		pos = e.End
	}
	out = append(out, normalized[pos:]...)
	if bytes.Equal(out, normalized) {
		return nil
	}
	return out
}

// RestoreLineSeparators writes corrected text with the file's original \r\n separators.
func RestoreLineSeparators(original, normalized []byte) []byte {
	if bytes.Contains(original, []byte("\r\n")) {
		return bytes.ReplaceAll(normalized, []byte("\n"), []byte("\r\n"))
	}
	return normalized
}
