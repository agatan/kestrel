package lint

import (
	"bytes"
	"cmp"
	"errors"
	"fmt"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/semantic"
	"github.com/agatan/kestrel/internal/syntax"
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
	// AtomicFix: Edits apply all together or not at all (custom rule fixes); the edits of other
	// issues apply one by one.
	AtomicFix bool
	// AddsImports and RemovesImports are the imports (FQ names) an atomic fix adds and removes:
	// selectEdits does not make two fixes that import different declarations with one simple
	// name, nor a fix that mentions the simple name of an import another fix removes.
	AddsImports, RemovesImports []string
	// Signature is detekt's Entity.signature of the finding's element (baseline ids).
	Signature string
}

// BaselineID is detekt's Issue.baselineId: <rule>:<file name>:<signature>.
func (i *Issue) BaselineID() string {
	return i.Rule + ":" + filepath.Base(i.Path) + ":" + i.Signature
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
	// ignoreAnnotated is detekt's AnnotationSuppressor: the rule's `ignoreAnnotated`
	// (annotation names or fully qualified name globs); findings under code annotated with one
	// are dropped.
	ignoreAnnotated []*JavaRegex
	// ignoreFunction is detekt's FunctionSuppressor: findings under the definition of a
	// matching function are dropped.
	ignoreFunction []functionMatcher
}

// Engine runs the configured rules over files (detekt's Analyzer).
type Engine struct {
	rules   []configuredRule
	filters pathFilters
	base    string
	// Autocorrect: produce the edits of correctable findings (--auto-correct).
	Autocorrect bool
	// Signatures: compute the issues' Signature (detekt baselines; off: empty).
	Signatures bool
	// ParserRustOracleCompat parses with syntax.Parser.RustOracleCompat: the Rust kestrel's known
	// parser deviations from kotlinc (error recovery), for the differential lint tests only.
	ParserRustOracleCompat bool
	// Unsupported lists the active rules of the Rust port that the Go port does not implement:
	// their findings are missing from the results.
	Unsupported []string
	// Warnings are rules skipped by configuration problems that do not fail the run: a regex
	// setting that neither RE2 nor the backtracking engine compiles (InvalidRegexError).
	Warnings []string
	// BaseRevision is the revision custom rules compare the files with (--base-ref; nil:
	// none, the comparisons match nothing).
	BaseRevision BaseRevision
	// typeResolution is detekt's --analysis-mode full: rules requiring types are instantiated.
	typeResolution bool
	// Modules are the modules of linted files by path (`kestrel check`: the Gradle project of the
	// detekt task that lints the file); a file without one is in the module of its build
	// directory under the base (moduleOf).
	Modules map[string]string
	// moduleDirs caches the build module of each directory (buildModuleOf).
	moduleDirsMu sync.Mutex
	moduleDirs   map[string]string
}

// NewEngine instantiates the active rules of providers (detekt RuleDescriptor.getRules: a
// rule runs if its rule set is active and the rule's `active` is true). Rules that need types
// do not run (detekt's --analysis-mode light).
func NewEngine(providers []Provider, config *Config, base string) (*Engine, error) {
	return newEngine(providers, config, base, false)
}

// NewEngineWithTypes is NewEngine in detekt's --analysis-mode full (Gradle tasks with a
// classpath, e.g. detektMain): rules requiring types run too, on files linted with
// LintWithSemantic.
func NewEngineWithTypes(providers []Provider, config *Config, base string) (*Engine, error) {
	return newEngine(providers, config, base, true)
}

// TypeResolution: the engine runs the rules requiring types.
func (e *Engine) TypeResolution() bool { return e.typeResolution }

// TypeAwareRuleCount is the number of active rules that need or use type resolution.
func (e *Engine) TypeAwareRuleCount() int {
	n := 0
	for i := range e.rules {
		if m := e.rules[i].meta; m.RequiresTypes || m.UsesTypes {
			n++
		}
	}
	return n
}

func newEngine(providers []Provider, config *Config, base string, typeResolution bool) (*Engine, error) {
	e := &Engine{base: base, typeResolution: typeResolution}
	for i := range providers {
		p := &providers[i]
		if p.Meta.RequiresTypes && !typeResolution {
			continue
		}
		if p.Create == nil {
			// Reported only when the rule is active.
			setCfg := config.Sub(p.Meta.RuleSet)
			if setCfg.Bool("active", true) && setCfg.Sub(p.Meta.ID).Bool("active", p.Meta.ActiveByDefault) {
				e.Unsupported = append(e.Unsupported, p.Meta.RuleSet+">"+p.Meta.ID)
			}
			continue
		}
		if err := e.configure(&p.Meta, config, nil, func(cfg *Config) (Rule, error) { return p.Create(&p.Meta, cfg) }); err != nil {
			return nil, err
		}
	}
	return e, nil
}

// AddCustomRules adds custom rules (kestrel-rules.yml, scripts), configured like the others: the
// detekt configuration of the rule over the rule's own settings. Rules that need types are
// skipped without type resolution.
func (e *Engine) AddCustomRules(custom []CustomRule, config *Config) error {
	for i := range custom {
		c := &custom[i]
		if c.Meta.RequiresTypes && !e.typeResolution {
			continue
		}
		if err := e.configure(&c.Meta, config, c.Defaults, c.Create); err != nil {
			return err
		}
	}
	return nil
}

// configure instantiates the rule of meta if its rule set is active and the rule's `active`
// is true (detekt RuleDescriptor.getRules).
func (e *Engine) configure(meta *RuleMeta, config, defaults *Config, create func(cfg *Config) (Rule, error)) error {
	setCfg := config.Sub(meta.RuleSet)
	if !setCfg.Bool("active", true) {
		return nil
	}
	cfg := setCfg.Sub(meta.ID)
	if defaults != nil {
		cfg = &Config{layers: append(slices.Clone(cfg.layers), defaults.layers...), parent: setCfg}
	}
	if !cfg.Bool("active", meta.ActiveByDefault) {
		return nil
	}
	rule, err := create(cfg)
	if invalid := (*InvalidRegexError)(nil); errors.As(err, &invalid) {
		e.Warnings = append(e.Warnings, fmt.Sprintf("%v; the rule %s>%s is skipped", err, meta.RuleSet, meta.ID))
		return nil
	}
	if err != nil {
		return err
	}
	r := configuredRule{meta: meta, rule: rule}
	if r.filter, err = e.filters.of(cfg); err != nil {
		return err
	}
	if r.setFilter, err = e.filters.of(setCfg); err != nil {
		return err
	}
	// detekt computeSeverity: rule, then rule set, then error.
	r.severity = parseSeverity(cfg.String("severity", setCfg.String("severity", "error")))
	r.aliases = cfg.StringList("aliases", nil)
	r.autocorrect = cfg.Bool("autoCorrect", false) && setCfg.Bool("autoCorrect", true)
	for _, g := range cfg.StringList("ignoreAnnotated", nil) {
		re, err := fullyQualifiedNameGlobRegex(meta, "ignoreAnnotated", g)
		if err != nil {
			return err
		}
		r.ignoreAnnotated = append(r.ignoreAnnotated, re)
	}
	for _, g := range cfg.StringList("ignoreFunction", nil) {
		m, ok := functionMatcherFromSignature(g)
		if !ok {
			return invalidConfig(meta, "ignoreFunction", fmt.Sprintf("malformed function signature %q", g))
		}
		r.ignoreFunction = append(r.ignoreFunction, m)
	}
	e.rules = append(e.rules, r)
	return nil
}

func (e *Engine) RuleCount() int { return len(e.rules) }

// relative is path relative to the base, "./"-prefixed; a path outside the base (only sharing
// a textual prefix with it, like /repo-other for /repo) stays as it is.
func (e *Engine) relative(path string) string {
	rel := path
	if r, ok := strings.CutPrefix(path, e.base); ok && (r == "" || r[0] == '/' || strings.HasSuffix(e.base, "/")) {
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

// Lint lints one parsed file (the two-phase rules finish over the facts of this file alone).
func (e *Engine) Lint(path string, tree *syntax.Tree) ([]Issue, error) {
	return e.lintAlone(path, tree, nil)
}

// LintWithSemantic lints one parsed file with its semantic model (tree must be the tree the
// model was built on; nil: rules requiring types are skipped for this file).
func (e *Engine) LintWithSemantic(path string, tree *syntax.Tree, backend semantic.Backend) ([]Issue, error) {
	return e.lintAlone(path, tree, backend)
}

func (e *Engine) lintAlone(path string, tree *syntax.Tree, backend semantic.Backend) ([]Issue, error) {
	issues, facts, err := e.lint(new(scratch), path, tree, backend)
	if err != nil {
		return nil, err
	}
	finished, err := e.Finish(facts)
	if err != nil {
		return nil, err
	}
	return append(issues, finished...), nil
}

// lint runs the rules over one file: the issues of the single-file rules and the facts the
// two-phase rules collected (Finish turns those into issues once every file is collected).
func (e *Engine) lint(s *scratch, path string, tree *syntax.Tree, backend semantic.Backend) ([]Issue, []Fact, error) {
	rel := e.relative(path)
	text := tree.Text()
	s.kinds.build(tree)
	kinds := &s.kinds
	suppressions := BuildSuppressions(tree, kinds)
	ctx := &s.ctx
	*ctx = FileContext{Path: path, RelPath: rel, Tree: tree, kinds: kinds, findings: ctx.findings[:0], emits: ctx.emits[:0], kdocs: ctx.kdocs, lineBuf: ctx.lineBuf, kdocArena: ctx.kdocArena[:0], leafBuf: ctx.leafBuf[:0], longestLine: -1,
		serial: fileSerials.Add(1), scriptEngines: ctx.scriptEngines, baseRev: e.BaseRevision}
	clear(ctx.scriptEngines)
	if backend != nil {
		ctx.semantic, ctx.hasSemantic = semantic.Semantic{B: backend}, true
	}
	clear(ctx.kdocs)
	ignored := s.ignored[:0]
	for i := range e.filters.filters {
		ignored = append(ignored, e.filters.filters[i].ignored(rel))
	}
	s.ignored = ignored
	linesBuilt := false
	lineCol := func(offset uint32) (uint32, uint32) {
		if !linesBuilt {
			s.lines.build(text)
			linesBuilt = true
		}
		return s.lines.LineCol(text, offset)
	}
	var issues []Issue
	var facts []Fact
	for i := range e.rules {
		r := &e.rules[i]
		if (r.setFilter >= 0 && ignored[r.setFilter]) || (r.filter >= 0 && ignored[r.filter]) {
			continue
		}
		if r.meta.RequiresTypes && backend == nil {
			continue
		}
		// A two-phase rule collects suppressed files too: other files' findings can depend on
		// their facts; suppression drops the findings anchored in them (Fact.Suppressed).
		_, twoPhase := r.rule.(projectRule)
		if !twoPhase && suppressions.IsSuppressed(tree, syntax.RootNode, r.meta.ID, r.meta.RuleSet, r.aliases) {
			continue
		}
		// Built on the first finding of a rule with ignoreAnnotated (it reads the imports).
		var excluder *annotationExcluder
		// excluded: a finding on n is dropped (@Suppress, detekt buildSuppressors: n or an
		// element around it is annotated with an ignoreAnnotated annotation, or lies in the
		// definition of an ignoreFunction function).
		excluded := func(n syntax.NodeID) bool {
			if suppressions.IsSuppressed(tree, n, r.meta.ID, r.meta.RuleSet, r.aliases) {
				return true
			}
			if len(r.ignoreAnnotated) > 0 {
				if excluder == nil {
					excluder = newAnnotationExcluder(tree, func(name string) bool {
						for _, x := range r.ignoreAnnotated {
							if x.Matches(name) {
								return true
							}
						}
						return false
					})
				}
				if aroundElement(tree, n, func(n syntax.NodeID) bool { return excluder.shouldExclude(tree, ctx.semantic, ctx.hasSemantic, n) }) {
					return true
				}
			}
			return len(r.ignoreFunction) > 0 && aroundElement(tree, n, func(n syntax.NodeID) bool {
				if tree.Kind(n) != syntax.FUN {
					return false
				}
				for i := range r.ignoreFunction {
					if r.ignoreFunction[i].matchesDeclaration(tree, ctx.semantic, ctx.hasSemantic, n) {
						return true
					}
				}
				return false
			})
		}
		ctx.current = r.meta
		// --auto-correct off wraps the config in detekt's DisabledAutoCorrectConfig.
		ctx.Autocorrect = e.Autocorrect && r.autocorrect
		ctx.findings = ctx.findings[:0]
		ctx.emits = ctx.emits[:0]
		r.rule.Check(ctx)
		for _, f := range ctx.findings {
			if excluded(f.Element) {
				continue
			}
			line, col := lineCol(f.Start)
			endLine, endCol := lineCol(f.End)
			issues = append(issues, Issue{
				Rule: r.meta.ID, RuleSet: r.meta.RuleSet, Path: path, Start: f.Start,
				Line: line, Column: col, EndLine: endLine, EndColumn: endCol,
				Message: f.Message, Edits: f.Edits, AtomicFix: f.Atomic, AddsImports: f.AddsImports, RemovesImports: f.RemovesImports, Severity: r.severity,
				// KtlintRule.emitFinding: correctable findings of an autocorrecting rule carry
				// the suppress reason "Auto correct".
				AutoCorrected: f.Correctable && ctx.Autocorrect,
			})
			if e.Signatures {
				issues[len(issues)-1].Signature = fullSignature(tree, f.Element, filepath.Base(path))
			}
		}
		for _, em := range ctx.emits {
			start, end := tree.Start(em.anchor), tree.End(em.anchor)
			line, col := lineCol(start)
			endLine, endCol := lineCol(end)
			f := Fact{
				Rule: r.meta.ID, RuleSet: r.meta.RuleSet, Key: em.key, Data: em.data, Path: path,
				Start: start, End: end, Line: line, Column: col, EndLine: endLine, EndColumn: endCol,
				Suppressed: excluded(em.anchor),
			}
			if e.Signatures {
				f.Signature = fullSignature(tree, em.anchor, filepath.Base(path))
			}
			facts = append(facts, f)
		}
	}
	if ctx.err != nil {
		return nil, nil, fmt.Errorf("%s: %w", path, ctx.err)
	}
	if ctx.Autocorrect || e.Autocorrect {
		// In the order the file's issues are reported and corrected (SortIssues is stable).
		ordered := make([]*Issue, 0, len(issues))
		for i := range issues {
			if len(issues[i].Edits) > 0 {
				ordered = append(ordered, &issues[i])
			}
		}
		slices.SortStableFunc(ordered, func(a, b *Issue) int {
			if a.Start != b.Start {
				return cmp.Compare(a.Start, b.Start)
			}
			return strings.Compare(a.Rule, b.Rule)
		})
		unmarkDiscardedCorrections(ordered)
	}
	return issues, facts, nil
}

// fileSerials numbers the linted files (FileContext.serial).
var fileSerials atomic.Uint64

// Source is a file to lint.
type Source struct {
	Path string
	Text []byte
}

// LintFiles parses and lints files in parallel, then finishes the two-phase rules over the
// facts of all files; issues are sorted by (path, offset, rule).
func (e *Engine) LintFiles(files []Source) ([]Issue, error) {
	results := make([][]Issue, len(files))
	facts := make([][]Fact, len(files))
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
				results[n], facts[n], errs[n] = e.lint(s, f.Path, &s.tree, nil)
			}
		}()
	}
	wg.Wait()
	var issues []Issue
	var all []Fact
	for n := range files {
		if errs[n] != nil {
			return nil, errs[n]
		}
		issues = append(issues, results[n]...)
		all = append(all, facts[n]...)
	}
	finished, err := e.Finish(all)
	if err != nil {
		return nil, err
	}
	issues = append(issues, finished...)
	SortIssues(issues)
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
// offset order, skipping an edit that overlaps an applied one, and all edits of an atomic fix
// when one of them would be skipped (nil: nothing changes).
func ApplyEdits(normalized []byte, issues []*Issue) []byte {
	edits, _ := selectEdits(issues)
	if len(edits) == 0 {
		return nil
	}
	var out []byte
	pos := uint32(0)
	for _, e := range edits {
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

type ownedEdit struct {
	Edit
	issue int
}

// orderedEdits are the edits of issues in the order ApplyEdits applies them (stable by start
// and end).
func orderedEdits(issues []*Issue) []ownedEdit {
	var edits []ownedEdit
	for i, is := range issues {
		for _, e := range is.Edits {
			edits = append(edits, ownedEdit{e, i})
		}
	}
	slices.SortStableFunc(edits, func(a, b ownedEdit) int {
		if a.Start != b.Start {
			return int(a.Start) - int(b.Start)
		}
		return int(a.End) - int(b.End)
	})
	return edits
}

// editsOverlap: a and b change a common byte, or one inserts strictly inside the other.
func editsOverlap(a, b Edit) bool { return a.Start < b.End && b.Start < a.End }

// selectEdits decides which edits of issues (of one file, in report order) apply, in offset
// order: an edit applies unless it starts before the end of an applied one. The edits of an
// atomic issue (AtomicFix) are decided together at its first edit: all apply, or none when one
// of them overlaps an applied edit or a pending edit of an atomic issue accepted before; an
// edit of an atomic issue equal to an applied edit is applied once (e.g. the same import added
// by two fixes). discarded marks the issues with an edit that does not apply. Without atomic
// issues this is the greedy selection detekt's autocorrection makes.
func selectEdits(issues []*Issue) (applied []ownedEdit, discarded []bool) {
	edits := orderedEdits(issues)
	discarded = make([]bool, len(issues))
	// own are the edits of each atomic issue, in order.
	own := make([][]ownedEdit, len(issues))
	for _, e := range edits {
		if issues[e.issue].AtomicFix {
			own[e.issue] = append(own[e.issue], e)
		}
	}
	// accepted: the atomic issues whose edits apply; pending: their edits not reached yet.
	accepted := make([]bool, len(issues))
	var acceptedOrder []int
	var pending []ownedEdit
	pos := uint32(0)
	isApplied := func(e Edit) bool {
		for i := len(applied) - 1; i >= 0 && applied[i].Start == e.Start; i-- {
			if applied[i].Edit == e {
				return true
			}
		}
		return false
	}
	conflictsPending := func(e ownedEdit) bool {
		return slices.ContainsFunc(pending, func(p ownedEdit) bool {
			return p.issue != e.issue && p.Edit != e.Edit && editsOverlap(p.Edit, e.Edit)
		})
	}
	for _, e := range edits {
		if !issues[e.issue].AtomicFix {
			if e.Start < pos || conflictsPending(e) {
				discarded[e.issue] = true
				continue
			}
			applied, pos = append(applied, e), e.End
			continue
		}
		if discarded[e.issue] {
			continue
		}
		if !accepted[e.issue] {
			mine := own[e.issue]
			fits := true
			for j, f := range mine {
				if isApplied(f.Edit) {
					continue
				}
				if f.Start < pos || conflictsPending(f) || (j > 0 && f.Start < mine[j-1].End) {
					fits = false
					break
				}
			}
			for _, other := range acceptedOrder {
				fits = fits && compatibleFixes(issues[e.issue], issues[other])
			}
			if !fits {
				discarded[e.issue] = true
				continue
			}
			accepted[e.issue] = true
			acceptedOrder = append(acceptedOrder, e.issue)
			pending = append(pending, mine...)
		}
		pending = slices.DeleteFunc(pending, func(p ownedEdit) bool { return p == e })
		if isApplied(e.Edit) {
			continue
		}
		applied, pos = append(applied, e), e.End
	}
	return applied, discarded
}

// compatibleFixes: the atomic fixes a and b can be made in one pass: they do not import two
// declarations with one simple name, and neither mentions (in its replacement texts) the simple
// name of an import the other removes.
func compatibleFixes(a, b *Issue) bool {
	simple := func(fq string) string { return fq[strings.LastIndexByte(fq, '.')+1:] }
	for _, x := range a.AddsImports {
		for _, y := range b.AddsImports {
			if x != y && simple(x) == simple(y) {
				return false
			}
		}
	}
	mentions := func(is *Issue, name string) bool {
		return slices.ContainsFunc(is.Edits, func(e Edit) bool { return containsWord(e.Replacement, name) })
	}
	for _, pair := range [][2]*Issue{{a, b}, {b, a}} {
		for _, fq := range pair[0].RemovesImports {
			if mentions(pair[1], simple(fq)) {
				return false
			}
		}
	}
	return true
}

// unmarkDiscardedCorrections clears AutoCorrected of the issues (of one file, in report order)
// whose edits ApplyEdits would not all apply (an overlapping edit came first): their fix is not
// made, so they are not auto-corrected.
func unmarkDiscardedCorrections(issues []*Issue) {
	_, discarded := selectEdits(issues)
	for i, d := range discarded {
		if d {
			issues[i].AutoCorrected = false
		}
	}
}

// RestoreLineSeparators writes corrected text with the file's original \r\n separators.
func RestoreLineSeparators(original, normalized []byte) []byte {
	if bytes.Contains(original, []byte("\r\n")) {
		return bytes.ReplaceAll(normalized, []byte("\n"), []byte("\r\n"))
	}
	return normalized
}

// aroundElement: pred holds for n or one of its ancestors.
func aroundElement(t *syntax.Tree, n syntax.NodeID, pred func(syntax.NodeID) bool) bool {
	if pred(n) {
		return true
	}
	for a, ok := t.ParentOK(n); ok; a, ok = t.ParentOK(a) {
		if pred(a) {
			return true
		}
	}
	return false
}

// Worker lints files one after another on one goroutine, reusing its buffers (an engine has one
// worker per goroutine).
type Worker struct {
	e *Engine
	s scratch
}

// ReadsOtherFiles reports whether an active rule reads the resolved bodies of other files
// through the semantic model (InspectDeclaration): SuspendFunWithCoroutineScopeReceiver,
// which follows the functions a function calls. Such a lint needs every file's bodies until
// it is done.
func (e *Engine) ReadsOtherFiles() bool {
	for i := range e.rules {
		if e.rules[i].meta.ID == "SuspendFunWithCoroutineScopeReceiver" {
			return true
		}
	}
	return false
}

// NewWorker is a worker of e.
func (e *Engine) NewWorker() *Worker {
	w := &Worker{e: e}
	w.s.parser.RustOracleCompat = e.ParserRustOracleCompat
	return w
}

// LintText parses text (line separators normalized, a script for .kts) and lints it without a
// semantic model: the file's issues and the facts of the two-phase rules (Engine.Finish).
func (w *Worker) LintText(path string, text []byte) ([]Issue, []Fact, error) {
	if err := w.s.parser.ParseInto(&w.s.tree, NormalizeLineSeparators(text), syntax.EntryFor(path)); err != nil {
		return nil, nil, fmt.Errorf("%s: %w", path, err)
	}
	return w.e.lint(&w.s, path, &w.s.tree, nil)
}

// LintTree lints a parsed file with its semantic model (nil: rules requiring types are skipped):
// the file's issues and the facts of the two-phase rules (Engine.Finish).
func (w *Worker) LintTree(path string, tree *syntax.Tree, backend semantic.Backend) ([]Issue, []Fact, error) {
	return w.e.lint(&w.s, path, tree, backend)
}

// SortIssues sorts issues like a lint run reports them: by path, offset and rule.
func SortIssues(issues []Issue) {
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
}
