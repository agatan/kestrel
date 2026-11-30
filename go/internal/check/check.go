package check

import (
	"cmp"
	"fmt"
	"io"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/agatan/ktrs/go/internal/project"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// Options are what `ktrs check` was asked to do.
type Options struct {
	Format Format
	Fix    bool
	// TypesOnly: the type check only (kotlinc's diagnostics); the lint is not run.
	TypesOnly bool
	// Version is the ktrs version of the JSON document.
	Version string
}

// Run is `ktrs check <dir>`: the process exit code (0 passed, 1 diagnostics, 2 ktrs could not
// check).
func Run(dir string, o Options, stdout, stderr io.Writer) int {
	out := NewOutput(o.Format, o.Version, stdout)
	code := run(dir, o, out, stderr)
	out.Finish(code, stderr)
	if err := out.Err(); err != nil {
		// The report did not reach its reader: never a pass.
		fmt.Fprintf(stderr, "error: the report could not be written: %v\n", err)
		return 2
	}
	return code
}

// warnUnsupported warns once about what the compilations ask of kotlinc that ktrs does not do:
// it can make the verdict differ from kotlinc's, so it is never silent.
func warnUnsupported(p *project.Project, stderr io.Writer) {
	args, plugins := map[string]int{}, map[string]int{}
	for _, s := range p.Sessions {
		for _, a := range s.Settings.IgnoredArgs() {
			args[a]++
		}
		for _, pl := range s.Plugins {
			if !pl.IsEmulated() {
				plugins[string(pl)]++
			}
		}
		for _, jar := range s.UnknownPluginJars {
			plugins[jar]++
		}
	}
	list := func(m map[string]int) string {
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		slices.Sort(keys)
		parts := make([]string, len(keys))
		for i, k := range keys {
			parts[i] = fmt.Sprintf("%s (%d compilations)", k, m[k])
		}
		return strings.Join(parts, ", ")
	}
	if len(args) > 0 {
		fmt.Fprintf(stderr, "warning: compiler arguments that ktrs does not interpret are ignored, the result may differ from kotlinc's: %s\n", list(args))
	}
	if len(plugins) > 0 {
		fmt.Fprintf(stderr, "warning: Kotlin compiler plugins that ktrs does not implement are checked as if absent, the result may differ from kotlinc's: %s\n", list(plugins))
	}
}

func run(dir string, o Options, out *Output, stderr io.Writer) int {
	t0 := time.Now()
	modelPath := filepath.Join(dir, "build", "ktrs", "model.json")
	model, err := project.LoadModel(modelPath)
	if err != nil {
		fmt.Fprintf(stderr, "error: %v\n", err)
		return 2
	}
	p, err := project.FromModel(model)
	if err != nil {
		fmt.Fprintf(stderr, "error: %v\n", err)
		return 2
	}
	warnUnsupported(p, stderr)
	for _, f := range p.Failed {
		fmt.Fprintf(stderr, "error: %s:%s was not exported by Gradle (no classpath) and is not checked: %s\n", f.Project, f.Task, f.Error)
	}
	// A compilation that is not checked is never a pass.
	uncheckedCompilations := len(p.Failed) > 0
	jdk := JdkImage()
	if jdk == "" {
		fmt.Fprintln(stderr, "warning: no JDK found (JAVA_HOME): JDK classes are not on the classpath")
	}
	lintResult := 0
	switch {
	case o.TypesOnly:
		fmt.Fprintln(stderr, "lint skipped (--types-only)")
	case model.DetektOmitted:
		// Never a pass: whether the project has detekt tasks is unknown.
		fmt.Fprintln(stderr, "error: the model was exported without the detekt tasks (-Pktrs.typesOnly), so the project cannot be linted: pass --types-only or export the model again without it")
		lintResult = 2
	default:
		// C5: the lint of the Rust ktrs is not ported; a check that skips it is never a pass.
		fmt.Fprintln(stderr, "error: the lint (detekt and ktlint) is not ported to the Go ktrs yet (docs/GO_REWRITE.md): pass --types-only for the type check alone")
		lintResult = 2
	}
	warn := func(msg string) { fmt.Fprintf(stderr, "warning: %s\n", msg) }
	st := loadStore(dir, warn)
	n := len(p.Sessions)
	analyze := make([]bool, n)
	for i := range analyze {
		analyze[i] = true
	}
	var keys []Key
	var parsed map[string]*syntax.Tree
	if k, c, err := fingerprints(p, jdk, st); err != nil {
		warn("the check cache is not used: " + err.Error())
	} else {
		keys, parsed = k, c.trees
		if c.read > 0 || len(c.known) != len(st.files) {
			if err := st.saveFiles(c); err != nil {
				warn("the file hash cache was not saved: " + err.Error())
			}
		}
		for i, s := range p.Sessions {
			cached, ok := st.sessions[s.Name]
			analyze[i] = !ok || cached.key != keys[i]
		}
	}
	tFingerprints := time.Since(t0)
	nAnalyzed := 0
	for _, a := range analyze {
		if a {
			nAnalyzed++
		}
	}
	typesResult := 2
	fresh, err := typeCheck(p, jdk, analyze, parsed, stderr)
	if err != nil {
		fmt.Fprintf(stderr, "error: %v\n", err)
	} else {
		reports := make([]*SessionReport, n)
		missing := ""
		for i, s := range p.Sessions {
			reports[i] = fresh[i]
			if reports[i] == nil {
				reports[i] = st.sessions[s.Name].report
			}
			if reports[i] == nil && missing == "" {
				missing = s.Name
			}
		}
		if missing != "" {
			// Not reachable with a consistent cache: never a silent pass.
			fmt.Fprintf(stderr, "error: no type-check result for %s\n", missing)
			return 2
		}
		typesResult = printTypeReport(reports, out, stderr)
		if keys != nil && (nAnalyzed > 0 || len(st.sessions) != n) {
			// A session that was not checked has no result to reuse: whether it can be checked
			// depends on files (build outputs of its dependencies) that its fingerprint does not
			// cover.
			var entries []typesSession
			for i, s := range p.Sessions {
				if !reports[i].Incomplete {
					entries = append(entries, typesSession{s.Name, keys[i].String(), reports[i]})
				}
			}
			if err := st.saveTypes(entries); err != nil {
				warn("the type-check cache was not saved: " + err.Error())
			}
		}
	}
	fmt.Fprintf(stderr, "cache: %d/%d sessions analyzed; fingerprints %v, total %v\n", nAnalyzed, n, tFingerprints, time.Since(t0))
	switch {
	case typesResult == 2 || lintResult == 2 || uncheckedCompilations:
		return 2
	case typesResult == 0 && lintResult == 0:
		return 0
	}
	return 1
}

// fingerprints are the cache keys of the sessions, and the contents read on the way.
func fingerprints(p *project.Project, jdk string, st *store) ([]Key, *contents, error) {
	names := map[string]bool{}
	for _, s := range p.Sessions {
		if names[s.Name] {
			return nil, nil, fmt.Errorf("two compilations are named %s", s.Name)
		}
		names[s.Name] = true
	}
	environment, err := environmentKey(jdk)
	if err != nil {
		return nil, nil, err
	}
	var paths []string
	for _, s := range p.Sessions {
		paths = append(paths, s.KotlinSources...)
		paths = append(paths, s.JavaSources...)
	}
	slices.Sort(paths)
	paths = slices.Compact(paths)
	c, err := contentKeys(paths, st.files, st.abi)
	if err != nil {
		return nil, nil, err
	}
	keys, err := sessionKeys(p, environment, c)
	if err != nil {
		return nil, nil, err
	}
	return keys, c, nil
}

// printTypeReport prints the type-check report of all sessions (in session order):
// diagnostics sorted by path and range, then internal errors.
func printTypeReport(reports []*SessionReport, out *Output, stderr io.Writer) int {
	skippedSessions := 0
	for _, r := range reports {
		if r.Incomplete {
			skippedSessions++
		}
	}
	if skippedSessions > 0 {
		// Not a verdict: these sessions were not checked (exit code 2 below).
		fmt.Fprintf(stderr, "error: %d sessions were not checked: a build output on their classpath does not exist (build it, e.g. the jar task of that project, and run again)\n", skippedSessions)
	}
	var reported []*ReportedDiagnostic
	for _, r := range reports {
		for i := range r.Diagnostics {
			reported = append(reported, &r.Diagnostics[i])
		}
	}
	slices.SortStableFunc(reported, func(a, b *ReportedDiagnostic) int {
		if c := comparePaths(a.Path, b.Path); c != 0 {
			return c
		}
		if c := cmp.Compare(a.Range[0], b.Range[0]); c != 0 {
			return c
		}
		return cmp.Compare(a.Range[1], b.Range[1])
	})
	errors := 0
	counts := map[string]int{}
	for _, d := range reported {
		counts[d.Factory]++
		if d.Fails {
			errors++
		}
		out.TypeDiagnostic(d)
	}
	nFailures, skipped := 0, 0
	for _, r := range reports {
		for _, f := range r.Failures {
			out.InternalError(f)
			errors++
			nFailures++
		}
		skipped += r.Skipped
	}
	fmt.Fprintf(stderr, "%d diagnostics (%d errors); %d diagnostics in incomplete sessions not reported; %d files failed\n", len(reported), errors, skipped, nFailures)
	factories := make([]string, 0, len(counts))
	for f := range counts {
		factories = append(factories, f)
	}
	slices.Sort(factories)
	for _, f := range factories {
		fmt.Fprintf(stderr, "  %s: %d\n", f, counts[f])
	}
	switch {
	case skippedSessions > 0:
		return 2
	case errors > 0:
		return 1
	}
	return 0
}

// comparePaths orders paths by components, as Rust's Path (`a/b` before `a-b`).
func comparePaths(a, b string) int {
	return slices.Compare(strings.Split(a, "/"), strings.Split(b, "/"))
}
