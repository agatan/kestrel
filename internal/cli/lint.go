package cli

import (
	"cmp"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/agatan/kestrel/internal/gitbase"
	"github.com/agatan/kestrel/internal/lint"
)

// lintCommand is cmd_lint of the Rust CLI. Rules and features without a Go implementation
// yet (see internal/lint's Engine.Unsupported) still lint everything else, then exit 2 with
// the list (C5): the result is never a silent pass.
func lintCommand(env Env, args []string) (code int) {
	var configPath, base, baseRef, detektVersion, baselinePath, writeBaselinePath, builtinRules *string
	format := "text"
	buildUpon := true
	autoCorrect, failOnStale := false, false
	var rulesFiles, paths []string
	next := func(i *int) *string {
		if *i+1 >= len(args) {
			return nil
		}
		*i++
		return &args[*i]
	}
	for i := 0; i < len(args); i++ {
		a := args[i]
		if a == "--" {
			// The end of the options: the rest are paths, also those starting with `-`.
			paths = append(paths, args[i+1:]...)
			break
		}
		switch a {
		case "--config":
			if configPath = next(&i); configPath == nil {
				return usage(env)
			}
		case "--rules":
			r := next(&i)
			if r == nil {
				return usage(env)
			}
			rulesFiles = append(rulesFiles, *r)
		case "--build-upon-default-config", "--build-upon-default-config=true":
			buildUpon = true
		case "--build-upon-default-config=false":
			buildUpon = false
		case "--base":
			if base = next(&i); base == nil {
				return usage(env)
			}
		case "--base-ref":
			if baseRef = next(&i); baseRef == nil {
				return usage(env)
			}
		case "--baseline":
			if baselinePath = next(&i); baselinePath == nil {
				return usage(env)
			}
		case "--write-baseline":
			if writeBaselinePath = next(&i); writeBaselinePath == nil {
				return usage(env)
			}
		case "--builtin-rules":
			if builtinRules = next(&i); builtinRules == nil {
				return usage(env)
			}
		case "--custom-only":
			none := "none"
			builtinRules = &none
		case "--fail-on-stale-baseline":
			failOnStale = true
		case "--detekt-version":
			if detektVersion = next(&i); detektVersion == nil {
				return usage(env)
			}
		case "--auto-correct":
			autoCorrect = true
		case "--format":
			f := next(&i)
			if f == nil {
				return usage(env)
			}
			format = *f
		default:
			if v, ok := strings.CutPrefix(a, "--base-ref="); ok {
				baseRef = &v
				continue
			}
			if len(a) > 1 && strings.HasPrefix(a, "-") {
				fmt.Fprintf(env.Stderr, "error: kestrel lint: unknown option %s\n", a)
				return usage(env)
			}
			paths = append(paths, a)
		}
	}
	// The same versions as detektVersion of .kestrel/config.yml and migrate-detekt: an unknown
	// one would silently lint in the default dialect.
	if detektVersion != nil {
		if err := lint.ValidDetektVersion(*detektVersion); err != nil {
			fmt.Fprintf(env.Stderr, "error: --detekt-version: %v\n", err)
			return 2
		}
	}
	// A missing target is a typo, not an empty project: linting nothing would pass silently (C5).
	for _, p := range paths {
		if _, err := os.Stat(p); err != nil {
			fmt.Fprintf(env.Stderr, "error: kestrel lint: %v\n", err)
			return 2
		}
	}
	baseDir := ""
	if base != nil {
		baseDir = *base
		// A value flag takes the next argument as is: `--base --bogus` fails here.
		if info, err := os.Stat(baseDir); err != nil {
			fmt.Fprintf(env.Stderr, "error: kestrel lint: --base: %v\n", err)
			return 2
		} else if !info.IsDir() {
			fmt.Fprintf(env.Stderr, "error: kestrel lint: --base %s is not a directory\n", baseDir)
			return 2
		}
	} else {
		wd, err := os.Getwd()
		if err != nil {
			fmt.Fprintf(env.Stderr, "error: %v\n", err)
			return 2
		}
		baseDir = wd
	}
	if c, err := canonicalize(baseDir); err == nil {
		baseDir = c
	}
	// .kestrel/config.yml in the base directory: the kestrel options (builtinRules,
	// failOnStaleBaseline, excludes, legacy detektVersion) and rule configuration over --config.
	project, err := lint.LoadProjectFile(baseDir)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	settings := project.Settings
	// Custom rules only unless built-in rules are selected (--builtin-rules over .kestrel/config.yml).
	selection := settings.BuiltinRules
	if builtinRules != nil {
		if selection, err = lint.ParseBuiltinRules(*builtinRules); err != nil {
			fmt.Fprintf(env.Stderr, "error: --builtin-rules: %v\n", err)
			return 2
		}
	}
	// The dialect: --detekt-version (legacy), else the selection's dialect preset, else
	// .kestrel/config.yml's.
	if detektVersion == nil {
		if v := cmp.Or(selection.DetektVersion(), settings.DetektVersion); v != "" {
			detektVersion = &v
		}
	}
	builtin := !selection.None()
	if baselinePath == nil {
		if d := lint.DefaultBaseline(baseDir); d != "" {
			baselinePath = &d
		}
	}
	if failOnStale && writeBaselinePath != nil {
		fmt.Fprintln(env.Stderr, "error: kestrel lint: --write-baseline and --fail-on-stale-baseline cannot be combined: the run replaces the baseline it would check")
		return 2
	}
	// --write-baseline replaces the baseline: failOnStaleBaseline of kestrel.yml does not apply.
	failOnStale = failOnStale || (settings.FailOnStaleBaseline && writeBaselinePath == nil)
	if failOnStale && baselinePath == nil {
		fmt.Fprintln(env.Stderr, "error: kestrel lint: --fail-on-stale-baseline (or failOnStaleBaseline of .kestrel/config.yml) needs --baseline or .kestrel/baseline.json")
		return 2
	}
	var user *lint.Config
	if configPath != nil {
		text, err := os.ReadFile(*configPath)
		if err == nil {
			user, err = lint.ParseConfig(string(text))
		}
		if err != nil {
			fmt.Fprintf(env.Stderr, "error: %s: %v\n", *configPath, err)
			return 2
		}
	}
	user = project.Over(user)
	// detekt 1.x (--detekt-version 1.x): its config dialect, with the detekt-formatting plugin.
	detekt1 := detektVersion != nil && lint.IsDetekt1(*detektVersion)
	providers := lint.Providers()
	var config *lint.Config
	if detekt1 {
		r := lint.Detekt1RulesOf(providers, true)
		providers = r.Providers
		config = lint.Detekt1EffectiveConfig(user, buildUpon, providers, true)
		if u := lint.UnportedActiveRules(config, r.Unported); builtin && len(u) > 0 {
			fmt.Fprintf(env.Stderr, "warning: detekt 1.x: %d active rules have no kestrel implementation (detekt 2 removed them) and are not checked: %s\n", len(u), strings.Join(u, ", "))
		}
	} else if detektVersion != nil && lint.IsDetekt2Alpha7OrLater(*detektVersion) {
		r := lint.Detekt2Alpha7RulesOf(providers)
		providers = r.Providers
		config = lint.Detekt2Alpha7EffectiveConfig(user, buildUpon, providers)
		if u := lint.UnportedActiveRules(config, r.Unported); builtin && len(u) > 0 {
			fmt.Fprintf(env.Stderr, "warning: detekt %s: %d active rules have no kestrel implementation and are not checked: %s\n", *detektVersion, len(u), strings.Join(u, ", "))
		}
	} else {
		config = lint.EffectiveConfig(user, buildUpon, providers)
	}
	// The config configures the selected built-in rules and the custom rules (active,
	// autoCorrect, excludes, their options).
	selected, err := selection.Filter(providers)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	engine, err := lint.NewEngine(selected, config, baseDir)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	if baseRef != nil {
		rev, err := gitbase.Open(baseDir, *baseRef)
		if err != nil {
			fmt.Fprintf(env.Stderr, "error: %v\n", err)
			return 2
		}
		defer func() {
			if err := rev.Close(); err != nil {
				fmt.Fprintf(env.Stderr, "error: --base-ref %s: %v\n", *baseRef, err)
				code = 2
			}
		}()
		engine.BaseRevision = rev
	}
	// Custom rules: --rules, .kestrel/rules.yml of the base directory, and the kestrel-rules.yml
	// next to the detekt config (or in the base directory).
	anchor := joinPath(baseDir, "detekt.yml")
	if configPath != nil {
		anchor = *configPath
	}
	custom, err := customRules(rulesFiles, lint.CustomRulesFiles(baseDir, []string{anchor}))
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	skippedTyped := 0
	for _, r := range custom {
		if r.Meta.RequiresTypes {
			skippedTyped++
		}
	}
	if skippedTyped > 0 {
		fmt.Fprintf(env.Stderr, "warning: %d custom rules need type resolution and are skipped (run `kestrel check` to apply them)\n", skippedTyped)
	}
	if err := engine.AddCustomRules(custom, config); err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	if engine.RuleCount() == 0 {
		// Nothing would be checked: never a silent pass.
		fmt.Fprintln(env.Stderr, "error: kestrel lint: no rule to run: add custom rules (.kestrel/rules.yml, --rules; rules requiring types need kestrel check) or select built-in rules (--builtin-rules all, builtinRules of .kestrel/config.yml)")
		return 2
	}
	for _, w := range engine.Warnings {
		fmt.Fprintf(env.Stderr, "warning: %s\n", w)
	}
	// detekt baseline: findings whose baseline id is listed are not reported. A missing file is
	// ignored, as detekt's Gradle plugin does, with a warning (an error with
	// --fail-on-stale-baseline: there is nothing to check); any other failure to read it is an
	// error (findings it lists would otherwise be reported or hidden by accident).
	var baseline *lint.Baseline
	if baselinePath != nil {
		_, statErr := os.Stat(*baselinePath)
		switch {
		case errors.Is(statErr, os.ErrNotExist) && failOnStale:
			fmt.Fprintf(env.Stderr, "error: --fail-on-stale-baseline: baseline %s does not exist\n", *baselinePath)
			return 2
		case errors.Is(statErr, os.ErrNotExist):
			fmt.Fprintf(env.Stderr, "warning: baseline %s does not exist: no finding is suppressed\n", *baselinePath)
		case statErr != nil:
			fmt.Fprintf(env.Stderr, "error: baseline: %v\n", statErr)
			return 2
		default:
			if baseline, err = lint.LoadBaseline(*baselinePath, baseDir); err != nil {
				fmt.Fprintf(env.Stderr, "error: baseline: %v\n", err)
				return 2
			}
			engine.Signatures = true
		}
	}
	if writeBaselinePath != nil {
		engine.Signatures = true
	}
	files := lint.CollectFiles(paths, func(w string) { fmt.Fprintf(env.Stderr, "warning: %s\n", w) })
	if files, err = withoutExcluded(files, baseDir, project); err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	sources, err := readAll(files)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	engine.Autocorrect = autoCorrect
	// Test-only: the differential lint tests compare with the Rust kestrel, whose parser deviates
	// from kotlinc in error recovery (docs/GO_REWRITE.md, deviations R1-R3).
	engine.ParserRustOracleCompat = os.Getenv("KESTREL_PARSER_RUST_ORACLE_COMPAT") == "1"
	start := time.Now()
	issues, err := engine.LintFiles(sources)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	for _, w := range lint.TakeRegexMatchFailures() {
		fmt.Fprintf(env.Stderr, "warning: %s\n", w)
	}
	if autoCorrect {
		if err := writeFixes(sources, issues); err != nil {
			fmt.Fprintf(env.Stderr, "error: %v\n", err)
			return 2
		}
	}
	// The baseline to write is of every finding, also those the --baseline suppresses.
	if writeBaselinePath != nil {
		n, err := lint.WriteBaseline(*writeBaselinePath, baseDir, issues, autoCorrect)
		if err != nil {
			fmt.Fprintf(env.Stderr, "error: --write-baseline: %v\n", err)
			return 2
		}
		fmt.Fprintf(env.Stderr, "wrote baseline %s with %d findings\n", *writeBaselinePath, n)
	}
	// After the rules ran: baselined findings are still auto-corrected (detekt
	// BaselineResultMapping).
	if baseline != nil {
		issues = lint.WithoutBaselined(issues, baseline, autoCorrect)
	}
	if writeBaselinePath != nil {
		// The new baseline applies to this run: what it lists is not reported.
		issues = slices.DeleteFunc(issues, func(i lint.Issue) bool { return !(autoCorrect && i.AutoCorrected) })
	}
	var stale []string
	if failOnStale && baseline != nil {
		stale = baseline.Stale()
		for _, id := range stale {
			fmt.Fprintf(env.Stderr, "error: stale baseline entry: %s (%s)\n", id, *baselinePath)
		}
		if len(stale) > 0 {
			fmt.Fprintf(env.Stderr, "%d stale baseline entries suppressed no finding: remove them from %s (or regenerate it with --write-baseline)\n", len(stale), *baselinePath)
		}
	}
	out := lint.Text(issues)
	if format == "checkstyle" {
		out = lint.Checkstyle(issues)
	}
	if _, err := env.Stdout.Write([]byte(out)); err != nil {
		fmt.Fprintf(env.Stderr, "error: writing the report: %v\n", err)
		return 2
	}
	fmt.Fprintf(env.Stderr, "%d files, %d rules, %d issues in %v\n", len(files), engine.RuleCount(), len(issues), time.Since(start).Round(time.Millisecond))
	if len(engine.Unsupported) > 0 {
		fmt.Fprintf(env.Stderr, "error: %d active rules or settings are not supported (docs/GO_REWRITE.md), their findings are missing: %s\n",
			len(engine.Unsupported), strings.Join(engine.Unsupported, ", "))
		return 2
	}
	if len(stale) > 0 {
		return 1
	}
	if detekt1 {
		policy := lint.FailurePolicyOf(config)
		if policy.Fails(policy.WeightedCount(issues)) {
			return 1
		}
		return 0
	}
	return lintExitCode(issues)
}

// withoutExcluded are files without those `excludes` of the project file lists (globs relative
// to the canonical base directory).
func withoutExcluded(files []string, baseDir string, project *lint.ProjectFile) ([]string, error) {
	if !project.HasExcludes() {
		return files, nil
	}
	var out []string
	for _, f := range files {
		abs, err := canonicalize(f)
		if err != nil {
			return nil, err
		}
		if rel, err := filepath.Rel(baseDir, abs); err == nil && filepath.IsLocal(rel) && project.Excluded(filepath.ToSlash(rel)) {
			continue
		}
		out = append(out, f)
	}
	return out, nil
}

// customRules are the custom rules of the --rules files plus the project's rules files.
func customRules(explicit, project []string) ([]lint.CustomRule, error) {
	files := slices.Clone(explicit)
	for _, f := range project {
		if !slices.Contains(files, f) {
			files = append(files, f)
		}
	}
	var rules []lint.CustomRule
	for _, f := range files {
		loaded, err := lint.LoadCustomRules(f)
		if err != nil {
			return nil, err
		}
		for _, r := range loaded {
			if slices.ContainsFunc(rules, func(x lint.CustomRule) bool { return x.Meta.RuleSet == r.Meta.RuleSet && x.Meta.ID == r.Meta.ID }) {
				return nil, fmt.Errorf("%s: rule `%s` is already defined by another rules file", f, r.Meta.ID)
			}
			rules = append(rules, r)
		}
	}
	return rules, nil
}

// lintExitCode is detekt's build failure: an error-severity issue that was not auto-corrected.
func lintExitCode(issues []lint.Issue) int {
	for _, i := range issues {
		if i.Severity == lint.SeverityError && !i.AutoCorrected {
			return 1
		}
	}
	return 0
}

// canonicalize is std::fs::canonicalize: absolute, symlinks resolved.
func canonicalize(p string) (string, error) {
	abs, err := filepath.Abs(p)
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(abs)
}

func fileExists(p string) bool {
	info, err := os.Stat(p)
	return err == nil && info.Mode().IsRegular()
}

func readAll(files []string) ([]lint.Source, error) {
	sources := make([]lint.Source, len(files))
	errs := make([]error, len(files))
	var wg sync.WaitGroup
	sem := make(chan struct{}, 16)
	for i, f := range files {
		wg.Add(1)
		sem <- struct{}{}
		go func() {
			defer func() { <-sem; wg.Done() }()
			text, err := os.ReadFile(f)
			sources[i], errs[i] = lint.Source{Path: f, Text: text}, err
		}()
	}
	wg.Wait()
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	return sources, nil
}

// writeFixes applies the autocorrect edits of issues to the files.
func writeFixes(sources []lint.Source, issues []lint.Issue) error {
	byPath := map[string][]*lint.Issue{}
	for i := range issues {
		if len(issues[i].Edits) > 0 {
			byPath[issues[i].Path] = append(byPath[issues[i].Path], &issues[i])
		}
	}
	for _, s := range sources {
		fileIssues := byPath[s.Path]
		if len(fileIssues) == 0 {
			continue
		}
		fixed := lint.ApplyEdits(lint.NormalizeLineSeparators(s.Text), fileIssues)
		if fixed == nil {
			continue
		}
		if err := lint.WriteCorrected(s.Path, lint.RestoreLineSeparators(s.Text, fixed)); err != nil {
			return err
		}
	}
	return nil
}
