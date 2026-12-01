package conformance

// The checker suite (crates/ktrs_resolve/tests/conformance_checkers.rs): every case of
// compiler/testData/diagnostics/{tests,testsWithStdLib} is resolved through BODY_RESOLVE and
// checked; the factories of the suite are scored in all positions (FP/FN lines), and the
// verdict of each test (any error of any factory) is compared with kotlinc's
// (RUN_PIPELINE_TILL).

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"runtime/debug"
	"slices"
	"sort"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/checkers"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// Stats are the counts of one factory.
type Stats struct{ Expected, Actual, Matched int }

// Outcome is the result of a run.
type Outcome struct {
	Stats       map[string]*Stats
	Run, Failed int
	Skipped     map[string]int
	// Verdicts by "kotlinc/ktrs" (accept, reject, unmarked).
	Verdicts map[string]int
	// Lines are the FP, FN, CRASH, KOTLINC-CRASH and VERDICT lines, keyed as the baselines
	// (`kind factory path:offset`, paths from compiler/testData/).
	Lines []string
	// Details are the FP/FN lines with the text at the position (for triage).
	Details []string
}

// scoredFactories are the factories of the Rust suite (FACTORIES and ALL_CASES_FACTORIES of
// conformance_checkers.rs, the definition of the scored set), plus KTRS_CONFORMANCE_EXTRA_FACTORIES.
func scoredFactories(repo string) ([]string, error) {
	path := filepath.Join(repo, "crates/ktrs_resolve/tests/conformance_checkers.rs")
	b, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	text := string(b)
	var out []string
	item := regexp.MustCompile(`(?m)^\s*"([A-Z0-9_]+)",`)
	for _, start := range []string{"const FACTORIES: &[&str] = &[", "const ALL_CASES_FACTORIES: &[&str] = &["} {
		i := strings.Index(text, start)
		if i < 0 {
			return nil, fmt.Errorf("%s: no %q", path, start)
		}
		body := text[i+len(start):]
		body = body[:strings.Index(body, "\n];")]
		for _, m := range item.FindAllStringSubmatch(body, -1) {
			out = append(out, m[1])
		}
	}
	for _, name := range strings.Split(os.Getenv("KTRS_CONFORMANCE_EXTRA_FACTORIES"), ",") {
		if name = strings.TrimSpace(name); name == "" {
			continue
		}
		if _, ok := resolver.FindFactory(name); !ok {
			return nil, fmt.Errorf("KTRS_CONFORMANCE_EXTRA_FACTORIES: unknown factory %s", name)
		}
		if !slices.Contains(out, name) {
			out = append(out, name)
		}
	}
	return out, nil
}

// collect lists the test files of dir: the `.fir.kt` variant of a test when it exists, never
// the other variants (`.ll.kt`, `.reversed.kt`, ...).
func collect(dir string, out *[]string) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	for _, e := range entries {
		p := filepath.Join(dir, e.Name())
		if e.IsDir() {
			if err := collect(p, out); err != nil {
				return err
			}
			continue
		}
		name := e.Name()
		stem, ok := strings.CutSuffix(name, ".kt")
		if !ok || strings.Contains(stem, ".") {
			continue
		}
		fir := filepath.Join(dir, stem+".fir.kt")
		switch _, err := os.Stat(fir); {
		case err == nil:
			*out = append(*out, fir)
		case errors.Is(err, fs.ErrNotExist):
			*out = append(*out, p)
		default:
			return err
		}
	}
	return nil
}

func skipCase(c *TestCase) string {
	for _, f := range c.Files {
		if !strings.HasSuffix(f.Name, ".kt") && !strings.HasSuffix(f.Name, ".java") {
			return "non-Kotlin files"
		}
	}
	for _, d := range c.Directives {
		switch d[0] {
		case "TARGET_BACKEND", "TARGET_PLATFORM":
			if !strings.Contains(d[1], "JVM") {
				return "non-JVM target"
			}
		case "API_VERSION", "LANGUAGE_VERSION":
			return "language version"
		case "FIR_DISABLE_LAZY_RESOLVE_CHECKS", "IGNORE_FIR", "IGNORE_K2", "ALLOW_KOTLIN_PACKAGE", "STDLIB_COMPILATION":
			return "special mode"
		case "IDE_MODE":
			return "IDE mode"
		}
	}
	for _, f := range c.Files {
		for _, n := range []string{"RichError", "WillBecomeValue", "KotlinActual", "IntroducedAt"} {
			if strings.Contains(f.Text, n) {
				return "newer stdlib or unported feature"
			}
		}
	}
	return ""
}

// caseLanguageSettings adds the analysis flags of a case: explicit API modes of their suites
// and directives, the return value checker, the JVM default mode.
func caseLanguageSettings(path, root, text string, c *TestCase, s resolver.LanguageVersionSettings) (resolver.LanguageVersionSettings, error) {
	s.ExplicitFeatures = cloneFeatures(s.ExplicitFeatures)
	if below(path, root, "tests/testsWithExplicitApi") {
		s.ExplicitApiMode = resolver.ExplicitApiStrict
	}
	if below(path, root, "tests/testsWithExplicitReturnTypes") {
		s.ExplicitReturnTypes = resolver.ExplicitApiStrict
	}
	byDirective := strings.Contains(text, "RETURN_VALUE_CHECKER_MODE: CHECKER") || strings.Contains(text, "RETURN_VALUE_CHECKER_MODE: FULL")
	s.ReturnValueChecker = below(path, root, "tests/crv") || below(path, root, "tests/crvFull") || byDirective
	// BaseDiagnosticConfiguration: the crv suites run with LANGUAGE +UnnamedLocalVariables.
	if below(path, root, "tests/crv") || below(path, root, "tests/crvFull") {
		if s.ExplicitFeatures == nil {
			s.ExplicitFeatures = map[string]bool{}
		}
		s.ExplicitFeatures["UnnamedLocalVariables"] = true
	}
	if below(path, root, "tests/crvFull/contracts") {
		if s.ExplicitFeatures == nil {
			s.ExplicitFeatures = map[string]bool{}
		}
		s.ExplicitFeatures["AllowReturnsResultOfContract"] = true
	}
	if v, ok := c.Directive("JVM_DEFAULT_MODE"); ok {
		m, err := resolver.JvmDefaultModeFromCompilerValue(strings.TrimSpace(v))
		if err != nil {
			return s, fmt.Errorf("%s: %w", path, err)
		}
		s.JvmDefaultMode = m
	}
	if v, ok := c.Directive("EXPLICIT_API_MODE"); ok {
		m, err := resolver.ExplicitApiModeFromCompilerValue(strings.ToLower(strings.TrimSpace(v)))
		if err != nil {
			return s, fmt.Errorf("%s: %w", path, err)
		}
		s.ExplicitApiMode = m
	}
	return s, nil
}

func cloneFeatures(m map[string]bool) map[string]bool {
	if m == nil {
		return nil
	}
	out := make(map[string]bool, len(m))
	for k, v := range m {
		out[k] = v
	}
	return out
}

// actualDiag is a reported diagnostic: test file index, range, factory, `severity: message`.
type actualDiag struct {
	file       int
	start, end uint32
	// psi: the PSI-view range is valid (start, end); the light-tree range (ltStart, ltEnd) is
	// valid when lt is.
	psi, lt          bool
	ltStart, ltEnd   uint32
	factory, message string
}

// caseResult is a run case.
type caseResult struct {
	c              *TestCase
	actual         []actualDiag
	disabled       []string
	internalErrors []string
}

// Suite is a loaded checker suite.
type Suite struct {
	Repo, Root string
	// BuildModules compiles the dependency modules missing from the cache (else a missing one is
	// an error).
	BuildModules bool
	env          *Environment
	features     map[string]upstreamFeature
	scored       []string
}

// NewSuite locates the test data and the environment (repo: the repository root).
func NewSuite(repo string) (*Suite, error) {
	env, err := LocateEnvironment(repo)
	if err != nil {
		return nil, err
	}
	kotlin := os.Getenv("KOTLIN_REPO")
	if kotlin == "" {
		kotlin = filepath.Join(repo, "third_party/kotlin")
	}
	features, err := upstreamFeatures(kotlin)
	if err != nil {
		return nil, err
	}
	scored, err := scoredFactories(repo)
	if err != nil {
		return nil, err
	}
	return &Suite{Repo: repo, Root: filepath.Join(kotlin, "compiler/testData/diagnostics"), env: env, features: features, scored: scored}, nil
}

// Files are the tests of the suite (filter: a substring of the paths to keep, "" all). An
// unreadable directory is an error, and so is a selection without tests.
func (s *Suite) Files(filter string) ([]string, error) {
	var files []string
	for _, d := range []string{"tests", "testsWithStdLib"} {
		if err := collect(filepath.Join(s.Root, d), &files); err != nil {
			return nil, fmt.Errorf("collecting the tests: %w", err)
		}
	}
	if filter != "" {
		files = slices.DeleteFunc(files, func(p string) bool { return !strings.Contains(p, filter) })
	}
	if len(files) == 0 {
		return nil, fmt.Errorf("no test under %s matches %q", s.Root, filter)
	}
	return files, nil
}

var upstreamPrefix = regexp.MustCompile(`^.*?compiler/testData/`)

// displayPath is a test path from compiler/testData/ (the baseline keys).
func displayPath(p string) string {
	return upstreamPrefix.ReplaceAllString(p, "compiler/testData/")
}

// kotlincInternalErrors are cases on which released kotlinc stops with the same internal error.
var kotlincInternalErrors = [][2]string{{"compiler/testData/diagnostics/tests/lambdaInCallInAnnotation.kt", "control flow graph for anonymous function must be present"}}

func crashLine(path, reason string) string {
	reason, _, _ = strings.Cut(reason, "\n")
	shown := displayPath(path)
	test := strings.ReplaceAll(shown, ".latestLV.kt", ".kt")
	kind := "CRASH"
	for _, k := range kotlincInternalErrors {
		if strings.HasSuffix(test, k[0]) && strings.HasSuffix(reason, k[1]) {
			kind = "KOTLINC-CRASH"
		}
	}
	return kind + " " + shown
}

type kotlincVerdict uint8

const (
	kotlincAccepts kotlincVerdict = iota + 1
	kotlincRejects
	kotlincUnmarked
)

// verdictOf is kotlinc's verdict of a test (0: none), from its directives: RUN_PIPELINE_TILL,
// FRONTEND meaning rejected only when the markup expects an error. markupHasError also counts
// the error factories DIAGNOSTICS disables (the test hides them, kotlinc still reports them).
func verdictOf(c *TestCase, markupHasError bool) kotlincVerdict {
	if c.HasDirective("IGNORE_ERRORS") {
		return 0
	}
	v, ok := c.Directive("RUN_PIPELINE_TILL")
	if !ok {
		return 0
	}
	switch strings.TrimSpace(v) {
	case "BACKEND":
		if c.HasDirective("IGNORE_FIR_DIAGNOSTICS") {
			return kotlincRejects
		}
		return kotlincAccepts
	case "FRONTEND":
		if markupHasError {
			return kotlincRejects
		}
		return kotlincUnmarked
	}
	return 0
}

// Run runs the cases of files on jobs goroutines.
func (s *Suite) Run(files []string, jobs int) *Outcome {
	out := &Outcome{Stats: map[string]*Stats{}, Skipped: map[string]int{}, Verdicts: map[string]int{}}
	for _, f := range s.scored {
		out.Stats[f] = &Stats{}
	}
	var mu sync.Mutex
	var next atomic.Int64
	var wg sync.WaitGroup
	for range max(jobs, 1) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				i := int(next.Add(1) - 1)
				if i >= len(files) {
					return
				}
				local := &Outcome{Stats: map[string]*Stats{}, Skipped: map[string]int{}, Verdicts: map[string]int{}}
				s.score(files[i], local)
				mu.Lock()
				out.merge(local)
				mu.Unlock()
			}
		}()
	}
	wg.Wait()
	slices.Sort(out.Lines)
	slices.Sort(out.Details)
	return out
}

func (o *Outcome) merge(x *Outcome) {
	for k, v := range x.Stats {
		s := o.Stats[k]
		if s == nil {
			s = &Stats{}
			o.Stats[k] = s
		}
		s.Expected += v.Expected
		s.Actual += v.Actual
		s.Matched += v.Matched
	}
	o.Run += x.Run
	o.Failed += x.Failed
	for k, v := range x.Skipped {
		o.Skipped[k] += v
	}
	for k, v := range x.Verdicts {
		o.Verdicts[k] += v
	}
	o.Lines = append(o.Lines, x.Lines...)
	o.Details = append(o.Details, x.Details...)
}

func (s *Suite) score(path string, out *Outcome) {
	r, skip, err := s.runCase(path)
	if skip != "" {
		out.Skipped[skip]++
		return
	}
	if err != nil {
		out.Failed++
		out.Lines = append(out.Lines, crashLine(path, err.Error()))
		if os.Getenv("KTRS_CONFORMANCE_DUMP") != "" {
			fmt.Fprintf(os.Stderr, "CRASH %s: %v\n", displayPath(path), err)
		}
		return
	}
	out.Run++
	c := r.c
	if os.Getenv("KTRS_CONFORMANCE_DUMP") != "" {
		var b strings.Builder
		for _, d := range r.actual {
			if !d.psi {
				continue
			}
			t := c.Files[d.file].Text
			line := strings.Count(t[:d.start], "\n") + 1
			fmt.Fprintf(&b, "ACTUAL %s %s:%d %s `%s` %s\n", displayPath(path), c.Files[d.file].Name, line, d.factory, strings.ReplaceAll(t[d.start:d.end], "\n", "\\n"), d.message)
		}
		for _, d := range c.Expected {
			t := c.Files[d.File].Text
			line := strings.Count(t[:d.Start], "\n") + 1
			fmt.Fprintf(&b, "EXPECTED %s %s:%d %s `%s`\n", displayPath(path), c.Files[d.File].Name, line, d.Name, strings.ReplaceAll(t[d.Start:d.End], "\n", "\\n"))
		}
		os.Stderr.WriteString(b.String())
	}
	if len(r.internalErrors) > 0 {
		out.Lines = append(out.Lines, crashLine(path, "internal error: "+r.internalErrors[0]))
	}
	scored := func(n string) bool { return slices.Contains(s.scored, n) && !slices.Contains(r.disabled, n) }
	isError := func(name string) bool {
		if name == "SYNTAX" {
			return true
		}
		f, ok := resolver.FindFactory(name)
		return name != "OTHER_ERROR_WITH_REASON" && ok && f.Severity == resolver.FactoryError
	}
	markupHasError := slices.ContainsFunc(c.Expected, func(d Diag) bool { return isError(d.Name) }) || slices.ContainsFunc(r.disabled, isError)
	if v := verdictOf(c, markupHasError); v != 0 {
		rejects := slices.ContainsFunc(r.actual, func(d actualDiag) bool { return d.psi && strings.HasPrefix(d.message, "error:") })
		key := map[kotlincVerdict]string{kotlincAccepts: "accept", kotlincRejects: "reject", kotlincUnmarked: "unmarked"}[v]
		ktrs := "accept"
		if rejects {
			ktrs = "reject"
		}
		out.Verdicts[key+"/"+ktrs]++
		switch {
		case v == kotlincAccepts && rejects:
			out.Lines = append(out.Lines, "VERDICT false-error "+displayPath(path))
		case v == kotlincRejects && !rejects:
			out.Lines = append(out.Lines, "VERDICT missed-error "+displayPath(path))
		case v == kotlincUnmarked && rejects:
			out.Lines = append(out.Lines, "VERDICT unmarked-error "+displayPath(path))
		}
	}
	type pos struct {
		file       int
		start, end uint32
	}
	type expectedPos struct {
		pos
		lightTree bool
	}
	// Per scored factory present in the case: the expected markers and the actual diagnostics.
	expected := map[string][]expectedPos{}
	actual := map[string][]actualDiag{}
	for _, d := range c.Expected {
		if scored(d.Name) && !strings.HasSuffix(c.Files[d.File].Name, ".java") {
			expected[d.Name] = append(expected[d.Name], expectedPos{pos{d.File, d.Start, d.End}, d.LightTreeOnly})
		}
	}
	for _, d := range r.actual {
		if scored(d.factory) {
			actual[d.factory] = append(actual[d.factory], d)
		}
	}
	factories := make([]string, 0, len(expected)+len(actual))
	for f := range expected {
		factories = append(factories, f)
	}
	for f := range actual {
		if _, ok := expected[f]; !ok {
			factories = append(factories, f)
		}
	}
	slices.Sort(factories)
	for _, f := range factories {
		// Multiset matching: kotlinc reports a diagnostic once per reportOn. A `{LT}` marker
		// matches the light-tree range of a diagnostic, the others its PSI-view range; an
		// unmatched diagnostic is an FP when the PSI view shows it.
		candidates := slices.Clone(actual[f])
		used := make([]bool, len(candidates))
		var unmatched []pos
		matched := 0
		for _, e := range expected[f] {
			found := false
			for i, a := range candidates {
				if used[i] || a.file != e.file {
					continue
				}
				if (e.lightTree && a.lt && a.ltStart == e.start && a.ltEnd == e.end) || (!e.lightTree && a.psi && a.start == e.start && a.end == e.end) {
					used[i], found = true, true
					matched++
					break
				}
			}
			if !found {
				unmatched = append(unmatched, e.pos)
			}
		}
		var extra []pos
		shown := 0
		for i, a := range candidates {
			if a.psi || used[i] {
				shown++
			}
			if !used[i] && a.psi {
				extra = append(extra, pos{a.file, a.start, a.end})
			}
		}
		st := out.Stats[f]
		if st == nil {
			st = &Stats{}
			out.Stats[f] = st
		}
		st.Expected += len(expected[f])
		st.Actual += shown
		st.Matched += matched
		line := func(kind string, p pos) {
			t := c.Files[p.file].Text
			out.Lines = append(out.Lines, fmt.Sprintf("%s %s %s:%d", kind, f, displayPath(path), p.start))
			out.Details = append(out.Details, fmt.Sprintf("%s %s %s:%d `%s`", kind, f, displayPath(path), p.start, strings.ReplaceAll(t[p.start:p.end], "\n", "\\n")))
		}
		for _, p := range extra {
			line("FP", p)
		}
		for _, p := range unmatched {
			line("FN", p)
		}
	}
}

// runCase resolves and checks one case: a skip reason, or the result (err: a failure).
func (s *Suite) runCase(path string) (res *caseResult, skip string, err error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, "unreadable", nil
	}
	// The test framework also accepts directives without a space after `//`.
	text := strings.ReplaceAll(strings.ReplaceAll(string(raw), "\n//FILE:", "\n// FILE:"), "\n//MODULE:", "\n// MODULE:")
	dependsOn := false
	for _, l := range strings.Split(text, "\n") {
		if strings.HasPrefix(l, "// MODULE:") && strings.Count(l, "(") >= 3 {
			dependsOn = true
		}
	}
	if strings.Contains(path, "/multiplatform/") || strings.Contains(text, "-common") || dependsOn {
		return nil, "multiplatform", nil
	}
	name := strings.ReplaceAll(filepath.Base(path), ".fir.kt", ".kt")
	switch {
	case below(path, s.Root, "tests/collectionLiterals"):
		return nil, "collection literals", nil
	case below(path, s.Root, "tests/headerMode"):
		return nil, "header mode", nil
	case strings.HasSuffix(path, "annotations/LoadAnnotationsOnAnnotationProperties_before.kt"):
		return nil, "binary module dependency", nil
	}
	// Released kotlinc stops with an internal error on these tests: there is no verdict or
	// diagnostic list to compare with (the Rust suite reports them as KOTLINC-CRASH when it
	// crashes the same way; the Go port does not crash there).
	for _, k := range kotlincInternalErrors {
		if strings.HasSuffix(displayPath(path), k[0]) {
			return nil, "kotlinc internal error", nil
		}
	}
	// A `.fail` file beside a test is the exception the upstream test infrastructure expects
	// from kotlinc on it (e.g. classLiteral/typealiases.kt: "Expected some types", KT-79187):
	// the markup is no output of kotlinc either.
	if _, err := os.Stat(strings.TrimSuffix(strings.TrimSuffix(path, ".kt"), ".latestLV") + ".fail"); err == nil {
		return nil, "kotlinc internal error", nil
	} else if !errors.Is(err, fs.ErrNotExist) {
		return nil, "", fmt.Errorf("checking for the .fail file of %s: %w", path, err)
	}
	c, perr := ParseTest(text, name)
	if perr != nil {
		return nil, "markup", nil
	}
	c.Directives = append(defaultDirectives(path, s.Root), c.Directives...)
	if r := skipCase(c); r != "" {
		return nil, r, nil
	}
	language, err := caseSettings(c.Directives, s.features)
	if err != nil {
		if se, ok := err.(skipError); ok {
			return nil, string(se), nil
		}
		return nil, "", err
	}
	// JvmDiagnosticConfiguration disables DEFAULT_UNUSED_DIAGNOSTICS but in these suites.
	var disabled []string
	if !below(path, s.Root, "tests/crv") && !below(path, s.Root, "tests/crvFull") && !below(path, s.Root, "tests/controlFlowAnalysis") && !below(path, s.Root, "tests/extraCheckers") {
		disabled = []string{"UNUSED_EXPRESSION", "UNUSED_LAMBDA_EXPRESSION"}
	}
	// Every `// DIAGNOSTICS:` line applies, in order ("-A -B", "-A, +B").
	for _, v := range c.DirectiveValues("DIAGNOSTICS") {
		for _, d := range strings.FieldsFunc(v, func(r rune) bool { return r == ',' || r == ' ' || r == '\t' }) {
			if n, ok := strings.CutPrefix(d, "-"); ok {
				disabled = append(disabled, n)
			} else if n, ok := strings.CutPrefix(d, "+"); ok {
				disabled = slices.DeleteFunc(disabled, func(x string) bool { return x == n })
			}
		}
	}
	// Java modules (module-info.java, FORCE_COMPILE_AS_JAVA_MODULE, ADDITIONAL_JAVA_MODULES) are
	// not ported to the Go harness.
	if strings.Contains(text, "FORCE_COMPILE_AS_JAVA_MODULE") || strings.Contains(text, "ADDITIONAL_JAVA_MODULES") ||
		slices.ContainsFunc(c.Files, func(f TestFile) bool { return filepath.Base(f.Name) == "module-info.java" }) {
		return nil, "Java modules (not in the Go harness)", nil
	}
	moduleNames := []string{"main"}
	if len(c.Modules) > 0 {
		moduleNames = nil
		for _, m := range c.Modules {
			moduleNames = append(moduleNames, m.Name)
		}
	}
	caseLang, err := caseLanguageSettings(path, s.Root, text, c, language)
	if err != nil {
		return nil, "", err
	}
	modules := make([]resolver.MemoryModule, len(moduleNames))
	perModule := moduleDirectives(text, moduleNames)
	for i, n := range moduleNames {
		modules[i] = resolver.MemoryModule{Name: n, Language: caseLang}
		modules[i].Language.ExplicitFeatures = cloneFeatures(caseLang.ExplicitFeatures)
		// JvmEnvironmentConfigurator: JVM_TARGET of the module, else JvmTarget.DEFAULT (1.8).
		target := "1.8"
		for _, d := range perModule[n] {
			if d[0] == "JVM_TARGET" {
				target = d[1]
			}
		}
		major, err := resolver.ParseJvmTarget(target)
		if err != nil {
			return nil, "", fmt.Errorf("%s: %w", path, err)
		}
		modules[i].Language.JvmTargetMajor = major
	}
	// `// MODULE: name(dependencies)(friends)(dependsOn)`.
	for _, line := range strings.Split(text, "\n") {
		spec, ok := strings.CutPrefix(line, "// MODULE:")
		if !ok {
			continue
		}
		spec = strings.TrimSpace(spec)
		n := spec
		if i := strings.IndexFunc(spec, func(r rune) bool { return r == '(' || r == ' ' || r == '\t' }); i >= 0 {
			n = spec[:i]
		}
		mi := slices.Index(moduleNames, n)
		if mi < 0 {
			continue
		}
		var groups [][]int
		for _, g := range strings.Split(spec[len(n):], ")") {
			g, ok := strings.CutPrefix(strings.TrimSpace(g), "(")
			if !ok {
				continue
			}
			var ids []int
			for _, d := range strings.Split(g, ",") {
				if j := slices.Index(moduleNames, strings.TrimSpace(d)); j >= 0 {
					ids = append(ids, j)
				}
			}
			groups = append(groups, ids)
		}
		modules[mi].Dependencies, modules[mi].Friends = nil, nil
		if len(groups) > 0 {
			modules[mi].Dependencies = groups[0]
		}
		if len(groups) > 1 {
			modules[mi].Friends = groups[1]
		}
		for _, f := range modules[mi].Friends {
			if !slices.Contains(modules[mi].Dependencies, f) {
				modules[mi].Dependencies = append(modules[mi].Dependencies, f)
			}
		}
	}
	// Test file indices by FileId (module order); helper files are -1.
	var fileOrder []int
	for mi, mn := range moduleNames {
		for fi, f := range c.Files {
			in := f.Module == mn
			if f.Module == "" {
				in = mi == 0
			}
			if !in {
				continue
			}
			modules[mi].Files = append(modules[mi].Files, resolver.MemoryFile{Name: f.Name, Text: f.Text})
			if !strings.HasSuffix(f.Name, ".java") {
				fileOrder = append(fileOrder, fi)
			}
		}
	}
	helpers := filepath.Join(s.Root, "helpers")
	for _, h := range []struct {
		directive string
		files     []string
	}{
		{"CHECK_TYPE", []string{"types/checkType.kt"}},
		{"CHECK_TYPE_WITH_EXACT", []string{"types/checkTypeWithExact.kt"}},
		{"WITH_COROUTINES", []string{"coroutines/CoroutineHelpers.kt", "coroutines/CoroutineUtil.kt"}},
		{"INFERENCE_HELPERS", []string{"inference/inferenceUtils.kt"}},
	} {
		if !c.HasDirective(h.directive) {
			continue
		}
		for _, f := range h.files {
			t, err := os.ReadFile(filepath.Join(helpers, f))
			if err != nil {
				return nil, "", err
			}
			kotlin := 0
			for _, mf := range modules[0].Files {
				if !strings.HasSuffix(mf.Name, ".java") {
					kotlin++
				}
			}
			fileOrder = slices.Insert(fileOrder, kotlin, -1)
			modules[0].Files = append(modules[0].Files, resolver.MemoryFile{Name: f, Text: string(t)})
		}
	}
	cp, err := s.env.Classpath(path, s.Root, c)
	if err != nil {
		return nil, "", err
	}
	bin, err := s.planBinaryModules(path, text, modules, cp)
	if err != nil {
		return nil, "", err
	}
	if err := s.ensureCompiled(bin); err != nil {
		if errors.Is(err, errModuleNotCompilable) {
			return nil, "dependency module does not compile", nil
		}
		return nil, "", err
	}
	settings := *checkers.DefaultDiagnosticSettings
	if v, ok := c.Directive("OPT_IN"); ok {
		settings.OptIn = append(slices.Clone(settings.OptIn), strings.FieldsFunc(v, func(r rune) bool { return r == ',' || r == ' ' || r == '\t' })...)
	}
	if c.HasDirective("DONT_WARN_ON_ERROR_SUPPRESSION") {
		settings.DontWarnOnErrorSuppression = true
	}
	actual, internalErrors, err := analyze(modules, cp, &settings, fileOrder)
	if err != nil {
		return nil, "", err
	}
	// FirDiagnosticsHandler drops UNDERSCORE_USAGE_WITHOUT_BACKTICKS of a CHECK_TYPE test.
	if c.HasDirective("CHECK_TYPE") {
		actual = slices.DeleteFunc(actual, func(d actualDiag) bool { return d.factory == "UNDERSCORE_USAGE_WITHOUT_BACKTICKS" })
	}
	return &caseResult{c: c, actual: actual, disabled: disabled, internalErrors: internalErrors}, "", nil
}

// analyze builds, resolves and checks the modules: the diagnostics of the test's files (a panic
// is an error).
func analyze(modules []resolver.MemoryModule, cp []string, settings *checkers.DiagnosticSettings, fileOrder []int) (actual []actualDiag, internalErrors []string, err error) {
	defer func() {
		if v := recover(); v != nil {
			err = fmt.Errorf("panic: %v\n%s", v, debug.Stack())
		}
	}()
	p, err := resolver.BuildMemoryProject(modules, cp, resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		return nil, nil, err
	}
	resolver.RunHeaderPhasesSequential(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	t := body.Run(phase, false)
	for _, f := range t.Failures {
		internalErrors = append(internalErrors, fmt.Sprint(f.Value))
	}
	ids := make([]sema.FileId, len(p.Trees))
	for i := range ids {
		ids[i] = sema.FileIdOf(i)
	}
	all := p.Resolver.Sink.TakeSorted()
	all = append(all, body.CollectDiagnostics(phase, ids)...)
	tree := func(f sema.FileId) *syntax.Tree { return p.Trees[f.Idx()] }
	checked := checkers.CheckFiles(phase, tree, ids, func(sema.SessionId) *checkers.DiagnosticSettings { return settings }, all)
	for _, d := range checked {
		fi := fileOrder[d.File.Idx()]
		if fi < 0 {
			continue
		}
		severity := "warning"
		if d.Severity == resolver.SeverityError {
			severity = "error"
		}
		// Untagged markup is positioned as the PSI view of the vendored test data shows it;
		// `{LT}` markup on the light tree.
		tree := p.Trees[d.File.Idx()]
		start, end, psi := settings.Range(d, tree, resolver.ViewPsi)
		ltStart, ltEnd, lt := settings.Range(d, tree, resolver.ViewLightTree)
		if !psi && !lt {
			continue
		}
		message := severity + ": " + resolver.RenderMessageOrRaw(d.Factory, d.Args)
		actual = append(actual, actualDiag{file: fi, start: start, end: end, psi: psi, lt: lt, ltStart: ltStart, ltEnd: ltEnd,
			factory: d.Factory, message: message})
		// The test data marks every text range of a diagnostic.
		psiMore, ltMore := settings.AdditionalRanges(d, tree, resolver.ViewPsi), settings.AdditionalRanges(d, tree, resolver.ViewLightTree)
		for i := range max(len(psiMore), len(ltMore)) {
			a := actualDiag{file: fi, factory: d.Factory, message: message}
			if i < len(psiMore) {
				a.psi, a.start, a.end = true, psiMore[i][0], psiMore[i][1]
			}
			if i < len(ltMore) {
				a.lt, a.ltStart, a.ltEnd = true, ltMore[i][0], ltMore[i][1]
			}
			actual = append(actual, a)
		}
	}
	return actual, internalErrors, nil
}

// Baseline renders lines as a baseline (`key xCOUNT`, sorted).
func Baseline(lines []string) string {
	counts := map[string]int{}
	for _, l := range lines {
		counts[l]++
	}
	keys := make([]string, 0, len(counts))
	for k := range counts {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	var b strings.Builder
	b.WriteString("# FP/FN/CRASH/VERDICT lines of the Go checker suite (internal/conformance); `key xCOUNT`.\n")
	for _, k := range keys {
		fmt.Fprintf(&b, "%s x%d\n", k, counts[k])
	}
	return b.String()
}

// Summary is the human-readable totals of an outcome.
func (o *Outcome) Summary() string {
	var b strings.Builder
	skipped := 0
	for _, n := range o.Skipped {
		skipped += n
	}
	fmt.Fprintf(&b, "tests run %d, skipped %d, failed %d\n", o.Run, skipped, o.Failed)
	reasons := make([]string, 0, len(o.Skipped))
	for r := range o.Skipped {
		reasons = append(reasons, r)
	}
	slices.Sort(reasons)
	for _, r := range reasons {
		fmt.Fprintf(&b, "  skip %s: %d\n", r, o.Skipped[r])
	}
	te, ta, tm := 0, 0, 0
	for _, s := range o.Stats {
		te, ta, tm = te+s.Expected, ta+s.Actual, tm+s.Matched
	}
	fmt.Fprintf(&b, "TOTAL expected %d actual %d matched %d precision %.2f%% recall %.2f%%\n", te, ta, tm, 100*float64(tm)/float64(max(ta, 1)), 100*float64(tm)/float64(max(te, 1)))
	fp, fn, crash, verdict := 0, 0, 0, 0
	for _, l := range o.Lines {
		switch {
		case strings.HasPrefix(l, "FP "):
			fp++
		case strings.HasPrefix(l, "FN "):
			fn++
		case strings.HasPrefix(l, "CRASH "):
			crash++
		case strings.HasPrefix(l, "VERDICT "):
			verdict++
		}
	}
	fmt.Fprintf(&b, "FP %d, FN %d, CRASH %d, VERDICT %d\n", fp, fn, crash, verdict)
	n := func(k string) int { return o.Verdicts[k] }
	accepts, rejects := n("accept/accept")+n("accept/reject"), n("reject/reject")+n("reject/accept")
	fmt.Fprintf(&b, "VERDICTS kotlinc accepts %d: ktrs false errors %d; kotlinc rejects %d: ktrs misses %d; unmarked: ktrs errors %d\n",
		accepts, n("accept/reject"), rejects, n("reject/accept"), n("unmarked/reject"))
	return b.String()
}

// DefaultJobs is the parallelism of a run (KTRS_CONFORMANCE_JOBS, else GOMAXPROCS).
func DefaultJobs() int {
	var j int
	if _, err := fmt.Sscan(os.Getenv("KTRS_CONFORMANCE_JOBS"), &j); err == nil && j > 0 {
		return j
	}
	return runtime.GOMAXPROCS(0)
}
