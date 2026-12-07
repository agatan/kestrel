package check

import (
	"cmp"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/agatan/kestrel/internal/gitbase"
	"github.com/agatan/kestrel/internal/lint"
	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/syntax"
)

// Options are what `kestrel check` was asked to do.
type Options struct {
	Format Format
	Fix    bool
	// TypesOnly: the type check only (kotlinc's diagnostics); the lint is not run.
	TypesOnly bool
	// DetektTasks selects the detekt tasks to lint by name or path (--detekt-task; empty: the
	// `detektTasks` of kestrel.yml, else the default, lintTasks).
	DetektTasks []string
	// BaseRef is the git revision custom rules compare the files with (--base-ref; empty:
	// none).
	BaseRef string
	// JdkHome is the JDK whose classes are on every classpath (--jdk-home; empty: JAVA_HOME,
	// else the system's default JDK).
	JdkHome string
	// BuiltinRules selects the built-in (detekt, ktlint) rules that run next to the custom rules
	// (--builtin-rules, --custom-only; nil: `builtinRules` of kestrel.yml, default none). Without
	// detekt tasks in the model the rules lint the compilations' Kotlin sources, with type
	// resolution.
	BuiltinRules *lint.BuiltinRules
	// DetektConfig replaces the detekt config files of every linted task (--detekt-config;
	// empty: the tasks' own, and detekt.yml at the project root for the compilations linted
	// without detekt tasks).
	DetektConfig string
	// Baseline replaces the baseline of every linted task (--baseline; empty:
	// .kestrel/baseline.json when it exists, else the tasks' own).
	Baseline string
	// WriteBaseline writes the lint findings to this baseline (--write-baseline: kestrel's format,
	// detekt's for a .xml path); they are then not reported.
	WriteBaseline string
	// FailOnStaleBaseline: baseline entries that suppressed no finding fail the run
	// (--fail-on-stale-baseline; also `failOnStaleBaseline: true` of kestrel.yml).
	FailOnStaleBaseline bool
	// ExplainCache prints on stderr why each session missed the type-check cache
	// (--explain-cache).
	ExplainCache bool
	// NoStatCache hashes every jar, class directory, executable and JDK image by content: their
	// size and modification time recorded in the cache (files.json), which a checkout or restore
	// with fixed timestamps can repeat for other contents, are not trusted (--no-stat-cache,
	// CI=true). Source files are keyed by inode and change time as well and stay memoized.
	NoStatCache bool
	// Version is the kestrel version of the JSON document.
	Version string
	// keepBodies keeps every body (the release oracle of the tests).
	keepBodies bool
}

// Run is `kestrel check <dir>`: the process exit code (0 passed, 1 diagnostics, 2 kestrel could not
// check).
func Run(dir string, o Options, stdout, stderr io.Writer) int {
	out := NewOutput(o.Format, o.Version, stdout, stderr)
	code := run(dir, o, out, stderr)
	out.Finish(code, stderr)
	if err := out.Err(); err != nil {
		// The report did not reach its reader: never a pass.
		fmt.Fprintf(stderr, "error: the report could not be written: %v\n", err)
		return 2
	}
	return code
}

// warnUnsupported warns once about what the compilations ask of kotlinc that kestrel does not do:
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
		fmt.Fprintf(stderr, "warning: compiler arguments that kestrel does not interpret are ignored, the result may differ from kotlinc's: %s\n", list(args))
	}
	if len(plugins) > 0 {
		fmt.Fprintf(stderr, "warning: Kotlin compiler plugins that kestrel does not implement are checked as if absent, the result may differ from kotlinc's: %s\n", list(plugins))
	}
}

func run(dir string, o Options, out *Output, stderr io.Writer) (code int) {
	t0 := time.Now()
	modelPath := filepath.Join(dir, "build", "kestrel", "model.json")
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
	// Pass/fail follows the project's detekt autoCorrect like Gradle; files are only written
	// with --fix. Custom rules come from the kestrel-rules.yml next to the detekt config.
	var plan lintPlan
	groupsOK := true
	lo := lintOptions{fix: o.Fix, detektConfig: o.DetektConfig, baseline: o.Baseline, writeBaseline: o.WriteBaseline, failOnStale: o.FailOnStaleBaseline}
	if !o.TypesOnly {
		pf, err := lint.LoadProjectFile(model.RootDir)
		if err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			return 2
		}
		settings := pf.Settings
		lo.project, lo.builtin = pf, settings.BuiltinRules
		if lo.baseline == "" {
			lo.baseline = lint.DefaultBaseline(model.RootDir)
		}
		lo.detektVersion = settings.DetektVersion
		if o.BuiltinRules != nil {
			lo.builtin = *o.BuiltinRules
			lo.detektVersion = cmp.Or(o.BuiltinRules.DetektVersion(), lo.detektVersion)
		}
		// --write-baseline replaces the baseline: failOnStaleBaseline of kestrel.yml does not apply
		// to that run (the flag together with it is an error).
		lo.failOnStale = lo.failOnStale || (settings.FailOnStaleBaseline && o.WriteBaseline == "")
	}
	// Without detekt tasks in the model (none in the project, or left out of the export:
	// kestrelModel collects them only for detektTasks of .kestrel/config.yml or
	// -Pkestrel.includeDetekt) the rules lint the compilations' sources, configured by
	// .kestrel/config.yml over detekt.yml at the root.
	// A detekt task selection (--detekt-task, detektTasks of .kestrel/config.yml) names detekt
	// tasks: without them in the model it fails, it never falls back to the compilations.
	var selection []string
	selectionErr := error(nil)
	if !o.TypesOnly {
		selection, selectionErr = detektTaskSelection(model.RootDir, o.DetektTasks)
	}
	switch {
	case o.TypesOnly:
		fmt.Fprintln(stderr, "lint skipped (--types-only)")
	case selectionErr != nil:
		fmt.Fprintf(stderr, "error: %v\n", selectionErr)
		groupsOK = false
	case len(selection) > 0 && model.DetektOmitted:
		fmt.Fprintln(stderr, "error: the detekt task selection (--detekt-task, detektTasks of .kestrel/config.yml) names detekt tasks, but the model was exported without them: export it again (kestrelModel collects them for detektTasks, or with -Pkestrel.includeDetekt)")
		groupsOK = false
	case len(selection) == 0 && len(model.Detekt) == 0:
		plan, groupsOK = prepareLint(compilationTasks(p), nil, model.RootDir, lo, stderr)
	default:
		if err := model.ListDetektSources(); err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			groupsOK = false
			break
		}
		plan, groupsOK = prepareLint(model.Detekt, selection, model.RootDir, lo, stderr)
	}
	groups := plan.groups
	// rev is the base revision (--base-ref; nil: none).
	var rev *gitbase.Revision
	if groupsOK && o.BaseRef != "" {
		if rev, err = gitbase.Open(model.RootDir, o.BaseRef); err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			groupsOK = false
		} else {
			defer func() {
				if err := rev.Close(); err != nil {
					fmt.Fprintf(stderr, "error: --base-ref %s: %v\n", o.BaseRef, err)
					code = 2
				}
			}()
			for _, g := range groups {
				g.engine.BaseRevision = rev
				// The base versions of the files are part of the results: the commit keys them.
				g.key = newHasher("base-ref").key(g.key).str(rev.Commit).finish()
			}
		}
	}
	// Type resolution (a compilation to check, a lint with type resolution) without the JDK's
	// classes leaves every java.* reference unresolved: a flood of false errors. An untyped lint
	// needs no JDK.
	jdk := ""
	if len(p.Sessions) > 0 || slices.ContainsFunc(groups, func(g *lintGroup) bool { return g.typed }) {
		if jdk, err = findJdk(o.JdkHome); err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			return 2
		}
	}
	warn := func(msg string) { fmt.Fprintf(stderr, "warning: %s\n", msg) }
	st := loadStore(dir, warn)
	var lintFiles []string
	for _, g := range groups {
		lintFiles = append(lintFiles, g.files...)
	}
	n := len(p.Sessions)
	analyze := make([]bool, n)
	for i := range analyze {
		analyze[i] = true
	}
	fp, err := fingerprints(p, jdk, lintFiles, st, !o.NoStatCache)
	var parsed map[string]*syntax.Tree
	if err != nil {
		warn("the check cache is not used: " + err.Error())
		fp = nil
	} else {
		parsed = fp.contents.trees
		for i, s := range p.Sessions {
			cached, ok := st.sessions[s.Name]
			analyze[i] = !ok || cached.inputs != fp.sessions[i]
		}
	}
	tFingerprints := time.Since(t0)
	// Lint keys and the sessions the uncached files of type-resolution groups need.
	containing := map[string][]int{}
	for i, s := range p.Sessions {
		for _, f := range s.KotlinSources {
			containing[f] = append(containing[f], i)
		}
	}
	lintKeys := make([][]*Key, len(groups))
	for gi, g := range groups {
		keys := make([]*Key, len(g.files))
		for i, f := range g.files {
			if fp == nil || o.Fix {
				continue
			}
			h := newHasher("lint").key(fp.environment).key(g.key).str(f).key(fp.contents.keys[f])
			if rev != nil {
				// The base version is read by the file's repository path, which a symbolic link
				// of its directory decides: a retargeted link is another base file.
				rel, inside, err := rev.RepoPath(f)
				if err != nil {
					// Not cached: the lint reads the base itself and reports the error.
					continue
				}
				h.u64(boolU64(inside)).str(rel)
			}
			if g.typed {
				for _, s := range containing[f] {
					h.key(fp.sessions[s].key())
				}
			}
			k := h.finish()
			keys[i] = &k
		}
		if g.typed {
			for i, f := range g.files {
				if keys[i] == nil || st.lint[*keys[i]] == nil {
					for _, s := range containing[f] {
						analyze[s] = true
					}
				}
			}
		}
		lintKeys[gi] = keys
	}
	if o.ExplainCache && fp != nil {
		explainCache(p, st, fp, analyze, stderr)
	}
	nAnalyzed := 0
	for _, a := range analyze {
		if a {
			nAnalyzed++
		}
	}
	typesResult := 2
	res := resolution{failed: true}
	// The uncached files of type-resolution groups are linted in the body phase (not with
	// --fix: a group lints the text earlier groups rewrote).
	var pl *pipelinedLint
	if !o.Fix && !o.TypesOnly && groupsOK {
		pl = newPipelinedLint(groups, lintKeys, st.lint)
	}
	var contentKeys map[string]Key
	if fp != nil {
		contentKeys = fp.contents.keys
	}
	// A file's bodies are released once its checkers and typed lint ran, unless something reads
	// them after the phase: --fix lints type-resolution groups after it, and a rule reading
	// other files' bodies (InspectDeclaration) reads them from any file's lint.
	evict := body.EvictionEnabled() && !o.keepBodies && !o.Fix && !slices.ContainsFunc(groups, func(g *lintGroup) bool { return g.typed && g.engine.ReadsOtherFiles() })
	fresh, typed, err := typeCheck(p, jdk, analyze, parsed, contentKeys, pl, evict, stderr)
	// A file read for the analysis that is not the content fingerprinted (changed during the
	// run): no result of this run is cached, as its keys would not describe it.
	changedDuringRun := typed != nil && len(typed.a.Changed) > 0
	if changedDuringRun {
		warn(fmt.Sprintf("%d files changed during the check (%s): the results are not cached", len(typed.a.Changed), typed.a.Changed[0]))
	}
	// Whether types.json describes this run's contents (the file memo is pinned otherwise).
	typesCurrent := false
	if err != nil {
		fmt.Fprintf(stderr, "error: %v\n", err)
	} else {
		res = resolution{typed: typed}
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
		// Nothing analyzed and every session cached: types.json already describes the contents.
		typesCurrent = fp != nil && !changedDuringRun && nAnalyzed == 0 && len(st.sessions) == n
		if fp != nil && !changedDuringRun && (nAnalyzed > 0 || len(st.sessions) != n) {
			// A session that was not checked has no result to reuse: whether it can be checked
			// depends on files (build outputs of its dependencies) that its fingerprint does not
			// cover.
			var entries []typesSession
			for i, s := range p.Sessions {
				if !reports[i].Incomplete {
					entries = append(entries, typesSession{s.Name, fp.sessions[i], reports[i]})
				}
			}
			if err := st.saveTypes(entries); err != nil {
				warn("the type-check cache was not saved: " + err.Error())
			} else {
				typesCurrent = true
			}
		}
	}
	if fp != nil && (fp.contents.read > 0 || len(fp.contents.known) != len(st.files) || fp.binaries.hashed > 0 || len(fp.binaries.known) != len(st.binaries)) {
		if err := st.saveFiles(fp.contents, fp.binaries, typesCurrent); err != nil {
			warn("the file hash cache was not saved: " + err.Error())
		}
	}
	lintResult := 0
	switch {
	case !groupsOK:
		lintResult = 2
	case o.TypesOnly:
	default:
		useCache := !res.failed
		cached := make([][]*fileLint, len(groups))
		nLinted := 0
		for gi, keys := range lintKeys {
			cached[gi] = make([]*fileLint, len(keys))
			for i, k := range keys {
				if k != nil && useCache {
					cached[gi][i] = st.lint[*k]
				}
				if cached[gi][i] == nil {
					nLinted++
				}
			}
		}
		typedFiles := map[string]bool{}
		for _, g := range groups {
			if g.full {
				for _, f := range g.taskFiles {
					typedFiles[f] = true
				}
			}
		}
		var results [][]*fileLint
		if !useCache {
			// The pipelined results are of the files a successful type check would not take
			// from the cache; without it every file is linted afresh.
			pl = nil
		}
		lintResult, results = runLint(plan, cached, res, modelPath, typedFiles, out, lo, pl, contentKeys, stderr)
		if results != nil && fp != nil && !o.Fix && useCache && !changedDuringRun {
			entries := map[Key]*fileLint{}
			for gi, keys := range lintKeys {
				for i, k := range keys {
					// A file whose text changed after it was fingerprinted is not cached.
					if k != nil && !results[gi][i].changed {
						entries[*k] = results[gi][i]
					}
				}
			}
			// Unchanged: every entry came from the cache, and no cached entry is stale.
			if nLinted > 0 || len(entries) != len(st.lint) {
				if err := st.saveLint(entries); err != nil {
					warn("the lint cache was not saved: " + err.Error())
				}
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

// fingerprintSet are the inputs of the cache keys.
type fingerprintSet struct {
	environment Key
	contents    *contents
	binaries    *binaries
	sessions    []sessionInputs
}

// fingerprints are the cache keys of the sessions and the contents of their sources and of the
// linted files.
// fingerprints keys the inputs; trustBinaryStat reuses the content key of a binary input whose
// recorded size and modification time are unchanged.
func fingerprints(p *project.Project, jdk string, lintFiles []string, st *store, trustBinaryStat bool) (*fingerprintSet, error) {
	knownBinaries := st.binaries
	if !trustBinaryStat {
		knownBinaries = nil
	}
	names := map[string]bool{}
	for _, s := range p.Sessions {
		if names[s.Name] {
			return nil, fmt.Errorf("two compilations are named %s", s.Name)
		}
		names[s.Name] = true
	}
	exe, err := os.Executable()
	if err != nil {
		return nil, fmt.Errorf("the kestrel executable: %w", err)
	}
	bins := []string{exe}
	if jdk != "" {
		bins = append(bins, jdk)
	}
	for _, s := range p.Sessions {
		bins = append(bins, s.BinaryClasspath...)
	}
	slices.Sort(bins)
	b, err := binaryKeys(slices.Compact(bins), knownBinaries)
	if err != nil {
		return nil, err
	}
	environment := environmentKey(exe, jdk, b)
	var paths []string
	for _, s := range p.Sessions {
		paths = append(paths, s.KotlinSources...)
		paths = append(paths, s.JavaSources...)
	}
	paths = append(paths, lintFiles...)
	slices.Sort(paths)
	paths = slices.Compact(paths)
	c, err := contentKeys(paths, st.files, st.abi)
	if err != nil {
		return nil, err
	}
	inputs, err := sessionKeys(p, environment, c, b)
	if err != nil {
		return nil, err
	}
	return &fingerprintSet{environment, c, b, inputs}, nil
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
