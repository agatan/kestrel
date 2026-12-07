package check

// The lint stage of `kestrel check`: the detekt tasks of the model (grouped by identical settings,
// one engine per group), linted with type resolution where detekt runs them in
// --analysis-mode full, incrementally over the lint cache. The port of the lint half of
// crates/kestrel/src/check.rs.

import (
	"bytes"
	"errors"
	"fmt"
	rsem "github.com/agatan/kestrel/internal/resolve/semantic"
	"io"
	"maps"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/agatan/kestrel/internal/lint"
	"github.com/agatan/kestrel/internal/project"
)

// projectConfigFile is the project's kestrel configuration file (overrides the detekt
// configuration).
const projectConfigFile = lint.ProjectConfigFile

// lintOptions are what the command line and kestrel.yml ask of the lint stage.
type lintOptions struct {
	// fix writes the auto-corrections (--fix).
	fix bool
	// builtin are the built-in rules that run next to the custom rules (--builtin-rules,
	// `builtinRules` of kestrel.yml; default none).
	builtin lint.BuiltinRules
	// detektConfig replaces the config files of every task (--detekt-config; empty: none).
	detektConfig string
	// baseline replaces the baseline of every task (--baseline; empty: none).
	baseline string
	// writeBaseline is the baseline file to write the findings to (--write-baseline).
	writeBaseline string
	// failOnStale: unused baseline entries fail the lint (--fail-on-stale-baseline).
	failOnStale bool
}

// lintPlan is the prepared lint stage.
type lintPlan struct {
	groups []*lintGroup
	// nTasks is the number of linted detekt tasks.
	nTasks int
	// baselines are the loaded baseline files, in task order (the stale check).
	baselines []*lint.Baseline
	// rootDir is the project directory (the files of kestrel's baselines are relative to it).
	rootDir string
}

// compilationTasks are the tasks linted when the model has no detekt tasks: one per compilation
// with Kotlin sources, in full analysis mode (its sources are type-resolved by the type check),
// the config files left to lintOptions.detektConfig or detekt.yml at the root.
func compilationTasks(p *project.Project) []project.DetektTask {
	// Selected built-in rules start from detekt's defaults, as without a detekt task.
	buildUpon := true
	var config []string
	if c := filepath.Join(p.RootDir, "detekt.yml"); isFile(c) {
		config = []string{c}
	}
	var out []project.DetektTask
	for _, s := range p.Sessions {
		if len(s.KotlinSources) == 0 {
			continue
		}
		out = append(out, project.DetektTask{Project: s.Compilation.Project, Task: s.Compilation.Task, Sources: slices.Clone(s.KotlinSources), Config: config,
			BuildUponDefaultConfig: &buildUpon,
			Classpath:              project.Resolved[[]string]{Value: []string{s.Name}}})
	}
	return out
}

// hasClasspath: Gradle resolved a classpath for the task, what makes it a type-resolution task.
func hasClasspath(t *project.DetektTask) bool {
	return !t.Classpath.Failed && len(t.Classpath.Value) > 0
}

// lintedTask: the detekt tasks `kestrel check` runs next to a task with a classpath are all but
// those without one. A task whose classpath Gradle could not resolve is linted without type
// resolution.
func lintedTask(t *project.DetektTask) bool {
	return t.Classpath.Failed || len(t.Classpath.Value) > 0
}

// lintTasks are the detekt tasks `kestrel check` lints. Without a selection: those with a
// classpath (detektMain, ...: they cover the plain task's files), or, when Gradle resolved none,
// all of them (the plain detekt task is then what covers the files: no type resolution). With a
// selection (--detekt-task, `detektTasks` of kestrel.yml): the tasks it names, by task name
// (`detekt`, `detektMain`) or path (`:app:detektMain`), the way CI runs them; a task without a
// classpath (the plain `detekt`) is linted without type resolution. A name that matches no task
// is an error: the lint would silently cover less than asked.
func lintTasks(detekt []project.DetektTask, selection []string) ([]*project.DetektTask, error) {
	var out []*project.DetektTask
	if len(selection) == 0 {
		any := slices.ContainsFunc(detekt, func(t project.DetektTask) bool { return hasClasspath(&t) })
		for i := range detekt {
			if !any || lintedTask(&detekt[i]) {
				out = append(out, &detekt[i])
			}
		}
		return out, nil
	}
	matched := make([]bool, len(selection))
	for i := range detekt {
		t := &detekt[i]
		path := strings.TrimRight(t.Project, ":") + ":" + t.Task
		selected := false
		for j, name := range selection {
			if name == t.Task || name == path {
				matched[j], selected = true, true
			}
		}
		if selected {
			out = append(out, t)
		}
	}
	for j, name := range selection {
		if !matched[j] {
			return nil, fmt.Errorf("detekt task %q (--detekt-task or `detektTasks` of %s) matches no detekt task of the model", name, projectConfigFile)
		}
	}
	return out, nil
}

// detektTaskSelection is the detekt task selection: the command line's, else the `detektTasks`
// list of kestrel.yml at the project root (nil: the default).
func detektTaskSelection(rootDir string, cli []string) ([]string, error) {
	if len(cli) > 0 {
		return cli, nil
	}
	pc := filepath.Join(rootDir, projectConfigFile)
	if !isFile(pc) {
		return nil, nil
	}
	text, err := os.ReadFile(pc)
	if err != nil {
		return nil, err
	}
	cfg, err := lint.ParseConfig(string(text))
	if err != nil {
		return nil, fmt.Errorf("%s: %w", pc, err)
	}
	raw := cfg.Raw("detektTasks")
	if raw == nil {
		return nil, nil
	}
	var selection []string
	switch raw.Kind {
	case lint.YString:
		selection, err = ParseDetektTaskSelectors(raw.Str)
	case lint.YSeq:
		if len(raw.Seq) == 0 {
			err = errors.New("lists no detekt task")
		}
		for _, item := range raw.Seq {
			if item.Kind != lint.YString {
				err = errors.New("entries must be strings")
				break
			}
			if err = validDetektTaskSelector(item.Str); err != nil {
				break
			}
			selection = append(selection, item.Str)
		}
	default:
		err = errors.New("must be a list of detekt task names or paths")
	}
	if err != nil {
		return nil, fmt.Errorf("%s: detektTasks: %w", pc, err)
	}
	return selection, nil
}

// ParseDetektTaskSelectors parses a comma-separated list of detekt task selectors
// (--detekt-task): every entry must be a valid selector (validDetektTaskSelector), so an empty
// or malformed entry (`""`, `a,,b`, `" "`) is an error, never a narrower selection.
func ParseDetektTaskSelectors(v string) ([]string, error) {
	var out []string
	for _, s := range strings.Split(v, ",") {
		if err := validDetektTaskSelector(s); err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	return out, nil
}

// validDetektTaskSelector: a task name (`detektMain`) or a task path (`:detekt`,
// `:app:detektMain`): no whitespace or commas, no empty path segment.
func validDetektTaskSelector(s string) error {
	if s == "" {
		return errors.New("empty detekt task selector")
	}
	if strings.ContainsAny(s, " \t\r\n,") {
		return fmt.Errorf("detekt task selector %q: whitespace or comma in a task name", s)
	}
	segments := strings.Split(s, ":")
	if len(segments) > 1 && segments[0] != "" {
		return fmt.Errorf("detekt task selector %q: a task path starts with `:`", s)
	}
	for i, seg := range segments {
		if seg == "" && i > 0 {
			return fmt.Errorf("detekt task selector %q: empty project or task name", s)
		}
	}
	return nil
}

// dialect is a task's detekt dialect.
type dialect uint8

const (
	dialectDetekt2 dialect = iota
	// dialectDetekt1: detekt 1.x without the detekt-formatting plugin.
	dialectDetekt1
	// dialectDetekt1Formatting: detekt 1.x with detekt-formatting on the plugin classpath.
	dialectDetekt1Formatting
	// dialectDetekt2Alpha7: detekt 2.0.0-alpha.7 or later (its defaults and rule sets).
	dialectDetekt2Alpha7
)

func detekt1Dialect(t *project.DetektTask) (dialect, error) {
	v := t.DetektVersion
	if v == nil {
		return dialectDetekt2, nil
	}
	if v.Failed {
		return 0, fmt.Errorf("%s:%s: the detekt classpath could not be resolved by Gradle: %s", t.Project, t.Task, v.Error)
	}
	if lint.IsDetekt2Alpha7OrLater(v.Value) {
		return dialectDetekt2Alpha7, nil
	}
	if !lint.IsDetekt1(v.Value) {
		return dialectDetekt2, nil
	}
	// A failed plugin classpath is reported as a warning with the plugin rules.
	if !t.PluginClasspath.Failed && slices.ContainsFunc(t.PluginClasspath.Value, func(j string) bool {
		return strings.HasPrefix(filepath.Base(j), "detekt-formatting-")
	}) {
		return dialectDetekt1Formatting, nil
	}
	return dialectDetekt1, nil
}

// lintGroup are detekt tasks with identical settings, linted by one engine.
type lintGroup struct {
	engine *lint.Engine
	// taskFiles are the task inputs (as given, for the type resolution of a failed check).
	taskFiles []string
	// files are the linted files: Kotlin sources and scripts, sorted.
	files       []string
	autoCorrect bool
	// full is detekt's --analysis-mode full (tasks with a classpath).
	full bool
	// typed: lints with the files' semantic models.
	typed bool
	// key is the settings' part of the files' cache keys.
	key Key
	// baselines are, by linted file, the baselines of the group's tasks that lint it (nil: a
	// task without a baseline). detekt runs every task: an issue is gone only if each of them
	// has it in its baseline.
	baselines map[string][]*lint.Baseline
	// detekt1: the build fails on detekt 1.x's maxIssues (per task) instead of severity error.
	detekt1 bool
	policy  lint.FailurePolicy
	// perTask are the files of each task of the group (detekt 1.x).
	perTask []map[string]bool
}

// fails is whether issues (of this group, after the baseline) fail the build.
func (g *lintGroup) fails(issues []lint.Issue) bool {
	if !g.detekt1 {
		return slices.ContainsFunc(issues, func(i lint.Issue) bool { return i.Severity == lint.SeverityError && !i.AutoCorrected })
	}
	for _, files := range g.perTask {
		var own []lint.Issue
		for _, i := range issues {
			if files[i.Path] {
				own = append(own, i)
			}
		}
		if g.policy.Fails(g.policy.WeightedCount(own)) {
			return true
		}
	}
	return false
}

type groupKey struct {
	configs     string
	buildUpon   bool
	base        string
	autoCorrect bool
	full        bool
	dialect     dialect
}

// prepareLint groups the detekt tasks with a classpath (detektMain, detektTest, ...: they cover
// the files of the plain detekt task and the generated sources) and builds their engines. Errors
// are reported; ok false is the lint's exit code 2 then.
func prepareLint(detekt []project.DetektTask, selection []string, rootDir string, lo lintOptions, stderr io.Writer) (lintPlan, bool) {
	fail := func(format string, args ...any) (lintPlan, bool) {
		fmt.Fprintf(stderr, "error: "+format+"\n", args...)
		return lintPlan{}, false
	}
	fix := lo.fix
	// A typo in the selection is an error even when there is nothing to lint.
	all := lint.Providers()
	if err := lo.builtin.Validate(all, lint.Detekt1RulesOf(all, true).Providers, lint.Detekt2Alpha7RulesOf(all).Providers); err != nil {
		return fail("%v", err)
	}
	if lo.writeBaseline != "" && lo.failOnStale {
		return fail("--write-baseline and --fail-on-stale-baseline cannot be combined: the run replaces the baseline it would check")
	}
	// skipped: nothing to lint, which the baseline options cannot work with.
	skipped := func(why string) (lintPlan, bool) {
		fmt.Fprintf(stderr, "%s: lint skipped\n", why)
		if lo.writeBaseline != "" || lo.failOnStale || lo.baseline != "" {
			return fail("--baseline, --write-baseline and --fail-on-stale-baseline need a lint, and %s", why)
		}
		return lintPlan{}, true
	}
	if len(detekt) == 0 {
		if len(selection) > 0 {
			return fail("detekt tasks %s are selected, but the model has no detekt tasks", strings.Join(selection, ", "))
		}
		return skipped("no detekt tasks and no Kotlin sources in the model")
	}
	tasks, err := lintTasks(detekt, selection)
	if err != nil {
		return fail("%v", err)
	}
	if len(selection) > 0 {
		names := make([]string, len(tasks))
		for i, t := range tasks {
			names[i] = strings.TrimRight(t.Project, ":") + ":" + t.Task
		}
		fmt.Fprintf(stderr, "linting the selected detekt tasks: %s\n", strings.Join(names, ", "))
	} else if !slices.ContainsFunc(tasks, hasClasspath) {
		// The project applies detekt but no task has a classpath (a plain detekt task only, or
		// Gradle could not resolve the source sets' classpaths): lint every task's inputs.
		names := make([]string, len(tasks))
		for i, t := range tasks {
			names[i] = t.Project + ":" + t.Task
		}
		fmt.Fprintf(stderr, "warning: no detekt task with a classpath (detektMain, ...) in the model: linting the inputs of %s without type resolution, rules requiring types are skipped\n", strings.Join(names, ", "))
	}
	for _, t := range tasks {
		if t.AllRules != nil && *t.AllRules && !lo.builtin.None() {
			return fail("%s: `allRules = true` is not supported yet", t.Project)
		}
	}
	// --detekt-config and --baseline replace the tasks' own (on copies: the model stays as read).
	for i, t := range tasks {
		c := *t
		if lo.detektConfig != "" {
			c.Config = []string{lo.detektConfig}
		}
		if lo.baseline != "" {
			c.Baseline = &lo.baseline
		}
		tasks[i] = &c
	}
	// detekt's Gradle plugin passes --analysis-mode full to tasks with a non-empty classpath
	// (detektMain, detektTest, ...) and light otherwise (detekt).
	fullMode := func(t *project.DetektTask) bool {
		if t.Classpath.Failed {
			fmt.Fprintf(stderr, "warning: %s:%s: the classpath could not be resolved by Gradle, rules requiring type resolution are skipped: %s\n", t.Project, t.Task, t.Classpath.Error)
			return false
		}
		return len(t.Classpath.Value) > 0
	}
	// detekt ignores a configured baseline file that does not exist; the stale check cannot.
	loaded := map[string]*lint.Baseline{}
	var baselines []*lint.Baseline
	taskBaseline := map[*project.DetektTask]*lint.Baseline{}
	anyBaseline := false
	for _, t := range tasks {
		if t.Baseline == nil {
			continue
		}
		if !isFile(*t.Baseline) {
			switch {
			case lo.failOnStale:
				return fail("--fail-on-stale-baseline: %s:%s: baseline %s does not exist", t.Project, t.Task, *t.Baseline)
			case lo.baseline != "":
				fmt.Fprintf(stderr, "warning: baseline %s does not exist: no finding is suppressed\n", lo.baseline)
				lo.baseline = ""
			}
			continue
		}
		// One baseline per file, however its path is spelled (relative, `..`, symbolic links).
		file, err := filepath.Abs(*t.Baseline)
		if err != nil {
			return fail("%s:%s: baseline: %v", t.Project, t.Task, err)
		}
		if resolved, err := filepath.EvalSymlinks(file); err == nil {
			file = resolved
		}
		b, ok := loaded[file]
		if !ok {
			if b, err = lint.LoadBaseline(*t.Baseline, rootDir); err != nil {
				return fail("%s:%s: baseline: %v", t.Project, t.Task, err)
			}
			loaded[file] = b
			baselines = append(baselines, b)
		}
		taskBaseline[t] = b
		anyBaseline = true
	}
	if lo.failOnStale && !anyBaseline {
		return fail("--fail-on-stale-baseline (or failOnStaleBaseline of %s) needs a baseline: no linted detekt task has one (pass --baseline)", projectConfigFile)
	}
	providers := lint.Providers()
	var plugins []*pluginRules
	seenJars := map[string]bool{}
	for _, t := range tasks {
		if lo.builtin.None() {
			// Without the built-in rules the detekt plugins' rule sets are not expected either.
			break
		}
		if t.PluginClasspath.Failed {
			fmt.Fprintf(stderr, "warning: %s:%s: the detekt plugin classpath could not be resolved by Gradle: %s\n", t.Project, t.Task, t.PluginClasspath.Error)
			continue
		}
		for _, jar := range t.PluginClasspath.Value {
			if seenJars[jar] {
				continue
			}
			seenJars[jar] = true
			p, err := readPlugin(jar)
			if err != nil {
				fmt.Fprintf(stderr, "warning: detekt plugin %v; its rules are not checked by kestrel\n", err)
				continue
			}
			if p != nil {
				plugins = append(plugins, p)
			}
		}
	}
	unimplemented := map[string][]string{}
	var engineWarnings []string
	unportedDetekt1 := map[string]bool{}
	unportedAlpha7 := map[string]bool{}
	type keyed struct {
		key     groupKey
		configs []string
		files   []string
		perTask [][]string
		tasks   []*project.DetektTask
	}
	var groups []*keyed
	for _, t := range tasks {
		d, err := detekt1Dialect(t)
		if err != nil {
			return fail("%v", err)
		}
		base := rootDir
		if t.BasePath != nil {
			base = *t.BasePath
		}
		autoCorrect := fix || (t.AutoCorrect != nil && *t.AutoCorrect)
		k := groupKey{strings.Join(t.Config, "\x00"), t.BuildUponDefaultConfig != nil && *t.BuildUponDefaultConfig, base, autoCorrect, fullMode(t), d}
		if i := slices.IndexFunc(groups, func(g *keyed) bool { return g.key == k }); i >= 0 {
			groups[i].files = append(groups[i].files, t.Sources...)
			groups[i].perTask = append(groups[i].perTask, t.Sources)
			groups[i].tasks = append(groups[i].tasks, t)
			continue
		}
		groups = append(groups, &keyed{k, t.Config, slices.Clone(t.Sources), [][]string{t.Sources}, []*project.DetektTask{t}})
	}
	// The type-resolution lint resolves the compilations of all files linted in full mode.
	anyFull := slices.ContainsFunc(groups, func(g *keyed) bool { return g.key.full && len(g.files) > 0 })
	var out []*lintGroup
	for _, kg := range groups {
		k := kg.key
		files := slices.Clone(kg.files)
		slices.Sort(files)
		files = slices.Compact(files)
		files = slices.DeleteFunc(files, func(f string) bool {
			ext := filepath.Ext(f)
			return ext != ".kt" && ext != ".kts"
		})
		key := newHasher("lint group")
		var user *lint.Config
		for i := len(kg.configs) - 1; i >= 0; i-- {
			c := kg.configs[i]
			text, err := os.ReadFile(c)
			if err != nil {
				return fail("%s: %v", c, err)
			}
			key.str(c).bytes(text)
			cfg, err := lint.ParseConfig(string(text))
			if err != nil {
				return fail("%s: %v", c, err)
			}
			// detekt: later config files override earlier ones.
			if user != nil {
				cfg = cfg.WithFallback(user)
			}
			user = cfg
		}
		// kestrel.yml at the project root overrides the detekt configuration (same format): rules
		// switched on or off, parameters, for kestrel only.
		if pc := filepath.Join(rootDir, projectConfigFile); isFile(pc) {
			text, err := os.ReadFile(pc)
			if err != nil {
				return fail("%s: %v", pc, err)
			}
			key.str(pc).bytes(text)
			cfg, err := lint.ParseConfig(string(text))
			if err != nil {
				return fail("%s: %v", pc, err)
			}
			// excludes: files (globs relative to the project root) kestrel does not lint.
			var excludes []*lint.Glob
			for _, g := range cfg.StringList("excludes", nil) {
				glob, err := lint.NewGlob(g)
				if err != nil {
					return fail("%s: excludes: %v", pc, err)
				}
				excludes = append(excludes, glob)
			}
			files = slices.DeleteFunc(files, func(f string) bool {
				// Path::strip_prefix: by components.
				rel := f
				if r, ok := strings.CutPrefix(f, strings.TrimSuffix(rootDir, "/")+"/"); ok {
					rel = r
				} else if f == rootDir {
					rel = ""
				}
				return slices.ContainsFunc(excludes, func(g *lint.Glob) bool { return g.Matches(rel) })
			})
			if user != nil {
				cfg = cfg.WithFallback(user)
			}
			user = cfg
		}
		// detekt 1.x: its rules (1.x ids and defaults) on the ported rules, its config dialect.
		groupProviders := providers
		var config *lint.Config
		// The baselines of the tasks of each file (nil: a task without one).
		baselines := map[string][]*lint.Baseline{}
		if anyBaseline {
			for _, t := range kg.tasks {
				for _, f := range t.Sources {
					baselines[f] = append(baselines[f], taskBaseline[t])
				}
			}
		}
		g := &lintGroup{taskFiles: kg.files, files: files, autoCorrect: k.autoCorrect, full: k.full, baselines: baselines}
		switch k.dialect {
		case dialectDetekt2:
			config = lint.EffectiveConfig(user, k.buildUpon, groupProviders)
		case dialectDetekt2Alpha7:
			r := lint.Detekt2Alpha7RulesOf(providers)
			groupProviders = r.Providers
			config = lint.Detekt2Alpha7EffectiveConfig(user, k.buildUpon, groupProviders)
			for _, u := range lint.UnportedActiveRules(config, r.Unported) {
				unportedAlpha7[u] = true
			}
		default:
			formatting := k.dialect == dialectDetekt1Formatting
			r := lint.Detekt1RulesOf(providers, formatting)
			groupProviders = r.Providers
			config = lint.Detekt1EffectiveConfig(user, k.buildUpon, groupProviders, formatting)
			for _, u := range lint.UnportedActiveRules(config, r.Unported) {
				unportedDetekt1[u] = true
			}
			g.detekt1, g.policy = true, lint.FailurePolicyOf(config)
			for _, files := range kg.perTask {
				set := make(map[string]bool, len(files))
				for _, f := range files {
					set[f] = true
				}
				g.perTask = append(g.perTask, set)
			}
		}
		// The config configures the selected built-in rules and the custom rules.
		groupProviders, err := lo.builtin.Filter(groupProviders)
		if err != nil {
			return fail("%v", err)
		}
		if k.full {
			g.engine, err = lint.NewEngineWithTypes(groupProviders, config, k.base)
		} else {
			g.engine, err = lint.NewEngine(groupProviders, config, k.base)
		}
		if err != nil {
			return fail("%v", err)
		}
		if len(g.engine.Unsupported) > 0 {
			// Every rule is ported; a gap here is a bug, never a silent pass.
			return fail("rules without a Go implementation: %s", strings.Join(g.engine.Unsupported, ", "))
		}
		// The custom rules: the kestrel-rules.yml next to each config file, or at the root for
		// tasks without one.
		anchors := kg.configs
		if len(anchors) == 0 {
			anchors = []string{filepath.Join(rootDir, "detekt.yml")}
		}
		custom, err := customRules(anchors)
		if err != nil {
			return fail("%v", err)
		}
		if err := g.engine.AddCustomRules(custom, config); err != nil {
			return fail("%v", err)
		}
		if len(plugins) > 0 {
			implemented := map[string]bool{}
			for _, p := range groupProviders {
				implemented[p.Meta.ID] = true
			}
			for _, c := range custom {
				implemented[c.Meta.ID] = true
			}
			for _, p := range plugins {
				unimplemented[p.jar] = append(unimplemented[p.jar], unimplementedActiveRules(p, config, implemented)...)
			}
		}
		for _, w := range g.engine.Warnings {
			if !slices.Contains(engineWarnings, w) {
				engineWarnings = append(engineWarnings, w)
			}
		}
		g.engine.Autocorrect = k.autoCorrect
		// The modules of the two-phase rules' facts: the Gradle project of the task.
		g.engine.Modules = map[string]string{}
		for _, t := range kg.tasks {
			for _, f := range t.Sources {
				g.engine.Modules[f] = t.Project
			}
		}
		// Baseline ids need the issues' signatures (part of the cached results).
		g.engine.Signatures = lo.writeBaseline != "" || slices.ContainsFunc(kg.tasks, func(t *project.DetektTask) bool { return taskBaseline[t] != nil })
		// The custom rules' files (customRules loads the kestrel-rules.yml next to each anchor).
		for _, c := range anchors {
			rules := filepath.Join(filepath.Dir(c), lint.CustomRulesFileName)
			if !isFile(rules) {
				continue
			}
			inputs, err := lint.CustomRuleInputFiles(rules)
			if err != nil {
				return fail("%v", err)
			}
			for _, f := range inputs {
				text, err := os.ReadFile(f)
				if err != nil {
					return fail("%s: %v", f, err)
				}
				key.str(f).bytes(text)
			}
		}
		g.typed = anyFull && k.full && g.engine.TypeAwareRuleCount() > 0
		key.str(k.base).u64(boolU64(k.buildUpon)).u64(boolU64(k.autoCorrect)).u64(boolU64(k.full)).u64(boolU64(g.typed)).u64(uint64(k.dialect)).u64(boolU64(g.engine.Signatures))
		// The built-in rules selected (the providers above) are part of the results.
		key.str(lo.builtin.String())
		g.key = key.finish()
		out = append(out, g)
	}
	if !slices.ContainsFunc(out, func(g *lintGroup) bool { return g.engine.RuleCount() > 0 }) {
		return skipped("no rule is active (built-in rules are off unless selected: builtinRules of " + projectConfigFile + ", --builtin-rules; custom rules: " + lint.CustomRulesFileName + ")")
	}
	for _, w := range engineWarnings {
		fmt.Fprintf(stderr, "warning: %s\n", w)
	}
	warnPlugins(unimplemented, stderr)
	if len(unportedAlpha7) > 0 && !lo.builtin.None() {
		list := slices.Sorted(maps.Keys(unportedAlpha7))
		fmt.Fprintf(stderr, "warning: detekt 2.0.0-alpha.7+: %d active rules have no kestrel implementation and are not checked: %s (deactivate them in kestrel.yml)\n", len(list), strings.Join(list, ", "))
	}
	if len(unportedDetekt1) > 0 && !lo.builtin.None() {
		list := slices.Sorted(func(yield func(string) bool) {
			for u := range unportedDetekt1 {
				if !yield(u) {
					return
				}
			}
		})
		fmt.Fprintf(stderr, "warning: detekt 1.x: %d active rules have no kestrel implementation (detekt 2 removed them) and are not checked: %s (deactivate them in kestrel.yml)\n", len(list), strings.Join(list, ", "))
	}
	return lintPlan{groups: out, nTasks: len(tasks), baselines: baselines, rootDir: rootDir}, true
}

func boolU64(b bool) uint64 {
	if b {
		return 1
	}
	return 0
}

func isFile(p string) bool {
	info, err := os.Stat(p)
	return err == nil && info.Mode().IsRegular()
}

// customRules are the custom rules of the kestrel-rules.yml next to each detekt config file.
func customRules(configs []string) ([]lint.CustomRule, error) {
	var files []string
	for _, c := range configs {
		if f := filepath.Join(filepath.Dir(c), lint.CustomRulesFileName); isFile(f) && !slices.Contains(files, f) {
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

// fileLint is the lint result of one file in one task group.
type fileLint struct {
	// Issues are in the engine's order (before the group's sort).
	Issues []lint.Issue `json:"issues"`
	// Facts are what the two-phase rules collected from the file: cached with its issues, so
	// that an incremental run collects only the changed files before the group's Finish.
	Facts []lint.Fact `json:"facts,omitempty"`
	// Skipped is why the file was linted without type resolution in a type-resolution group.
	Skipped string `json:"skipped,omitempty"`
	// changed: the text linted is not the content fingerprinted (changed during the run); the
	// result is not cached.
	changed bool
}

// resolution is the type-check resolution the type-resolution lint uses.
type resolution struct {
	typed *typedAnalysis
	// failed: the type check failed (reported); the lint resolves its compilations itself,
	// uncached.
	failed bool
}

// runLint lints the files of groups that have no cached result. It returns the exit code and,
// when the lint succeeded, every file's result (by group and file).
func runLint(plan lintPlan, cached [][]*fileLint, res resolution, modelPath string, typedFiles map[string]bool, out *Output, lo lintOptions, pl *pipelinedLint, contentKeys map[string]Key, stderr io.Writer) (int, [][]*fileLint) {
	t0 := time.Now()
	groups, write := plan.groups, lo.fix
	var toBaseline []lint.Issue
	typed := res.typed
	if res.failed && len(typedFiles) > 0 {
		var err error
		if typed, err = resolveTyped(modelPath, typedFiles, stderr); err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			return 2, nil
		}
	}
	tLint := time.Now()
	var allIssues []lint.Issue
	results := make([][]*fileLint, 0, len(groups))
	nFiles, fixedFiles, nTyped, nTypedFresh, nPipelined := 0, 0, 0, 0, 0
	skipped := map[string]int{}
	failed := false
	// The uncached files of every group, linted in one pool (groups are small and many: one
	// pool per group would leave cores idle). With --fix a group reads the files the groups
	// before it rewrote, as the Rust kestrel: one group at a time.
	sourcesOf := make([][]source, len(groups))
	freshOf := make([][]*fileLint, len(groups))
	// rewritten are the files --fix rewrote so far: later groups lint their new text (without
	// the resolved tree, which is of the old text).
	rewritten := map[string]bool{}
	// dirtyOf are the indices of the uncached files of each group (the order of sourcesOf).
	dirtyOf := make([][]int, len(groups))
	readGroup := func(gi int) error {
		g := groups[gi]
		var dirty []string
		dirtyOf[gi] = dirtyOf[gi][:0]
		for i, f := range g.files {
			if cached[gi][i] == nil {
				dirty = append(dirty, f)
				dirtyOf[gi] = append(dirtyOf[gi], i)
			}
		}
		var groupTyped *typedAnalysis
		if g.typed {
			groupTyped = typed
		}
		var err error
		sourcesOf[gi], err = groupSources(dirty, groupTyped, rewritten, contentKeys)
		return err
	}
	for gi, g := range groups {
		nFiles += len(g.files)
		if write {
			continue
		}
		if err := readGroup(gi); err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			return 2, nil
		}
	}
	if !write {
		var err error
		if freshOf, err = lintSourcesAfterPipeline(groups, typed, sourcesOf, dirtyOf, pl); err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			return 2, nil
		}
	}
	for gi, g := range groups {
		if write {
			err := readGroup(gi)
			if err == nil {
				only := make([][]source, len(groups))
				only[gi] = sourcesOf[gi]
				var all [][]*fileLint
				if all, err = lintSources(groups, typed, only); err == nil {
					freshOf[gi] = all[gi]
				}
			}
			if err != nil {
				fmt.Fprintf(stderr, "error: %v\n", err)
				return 2, nil
			}
		}
		sources, fresh := sourcesOf[gi], freshOf[gi]
		groupResults := make([]*fileLint, len(g.files))
		var issues []lint.Issue
		var facts []lint.Fact
		next := 0
		for i := range g.files {
			r := cached[gi][i]
			isFresh := r == nil
			if isFresh {
				r = fresh[next]
				next++
			}
			if g.typed {
				if r.Skipped != "" {
					skipped[r.Skipped]++
				} else {
					nTyped++
					if isFresh {
						nTypedFresh++
						if _, _, ok := pl.result(gi, i, typed); ok {
							nPipelined++
						}
					}
				}
			}
			issues = append(issues, r.Issues...)
			facts = append(facts, r.Facts...)
			groupResults[i] = r
		}
		// The two-phase rules finish over the facts of the whole group, cached or not.
		finished, err := g.engine.Finish(facts)
		if err != nil {
			fmt.Fprintf(stderr, "error: %v\n", err)
			return 2, nil
		}
		issues = append(issues, finished...)
		lint.SortIssues(issues)
		if g.autoCorrect && write {
			// Only uncached files are in sources: --fix uses no cached results.
			written, err := writeFixes(sources, issues)
			if err != nil {
				fmt.Fprintf(stderr, "error: %v\n", err)
				return 2, nil
			}
			fixedFiles += len(written)
			for _, p := range written {
				rewritten[p] = true
			}
		}
		// --write-baseline writes every finding, also those a baseline suppresses.
		if lo.writeBaseline != "" {
			toBaseline = append(toBaseline, issues...)
		}
		// BaselineResultMapping.filterByBaseline: after the rules ran (auto-corrections apply).
		// Every baseline that lists the finding records the match (the stale check).
		issues = slices.DeleteFunc(issues, func(i lint.Issue) bool {
			lists := g.baselines[i.Path]
			all := len(lists) > 0
			var seen []*lint.Baseline
			for _, b := range lists {
				switch {
				case b == nil:
					all = false
				case slices.Contains(seen, b):
				default:
					seen = append(seen, b)
					if !b.Suppresses(&i, write) {
						all = false
					}
				}
			}
			return all
		})
		if lo.writeBaseline != "" {
			// The new baseline applies to this run: what it lists is not reported.
			issues = slices.DeleteFunc(issues, func(i lint.Issue) bool { return !(write && i.AutoCorrected) })
		}
		failed = failed || g.fails(issues)
		allIssues = append(allIssues, issues...)
		results = append(results, groupResults)
	}
	for _, w := range lint.TakeRegexMatchFailures() {
		fmt.Fprintf(stderr, "warning: %s\n", w)
	}
	reasons := make([]string, 0, len(skipped))
	for r := range skipped {
		reasons = append(reasons, r)
	}
	slices.Sort(reasons)
	for _, r := range reasons {
		fmt.Fprintf(stderr, "warning: %d files linted without type resolution (%s); rules requiring types are skipped for them\n", skipped[r], r)
	}
	if slices.ContainsFunc(groups, func(g *lintGroup) bool { return g.typed }) {
		// The pipelined files were linted during body resolution, before tLint.
		fmt.Fprintf(stderr, "%d files linted with type resolution (%d not cached, %d of them during body resolution); %v after type resolution\n",
			nTyped, nTypedFresh, nPipelined, time.Since(tLint).Round(time.Millisecond))
	}
	out.Lint(allIssues)
	corrected := 0
	for _, i := range allIssues {
		if i.AutoCorrected {
			corrected++
		}
	}
	fmt.Fprintf(stderr, "%d detekt tasks, %d files, %d issues (%d auto-corrected, %d files rewritten) in %v\n", plan.nTasks, nFiles, len(allIssues), corrected, fixedFiles, time.Since(t0).Round(time.Millisecond))
	if lo.writeBaseline != "" {
		n, err := lint.WriteBaseline(lo.writeBaseline, plan.rootDir, toBaseline, write)
		if err != nil {
			fmt.Fprintf(stderr, "error: --write-baseline: %v\n", err)
			return 2, nil
		}
		fmt.Fprintf(stderr, "wrote baseline %s with %d findings\n", lo.writeBaseline, n)
	}
	if lo.failOnStale {
		stale := 0
		for _, b := range plan.baselines {
			for _, e := range b.Stale() {
				fmt.Fprintf(stderr, "error: stale baseline entry: %s (%s)\n", e, b.Path)
				out.StaleBaselineEntry(b.Path, e)
				stale++
			}
		}
		if stale > 0 {
			fmt.Fprintf(stderr, "%d stale baseline entries suppressed no finding: remove them (or regenerate the baseline with --write-baseline)\n", stale)
			failed = true
		}
	}
	if failed {
		return 1, results
	}
	return 0, results
}

// source is a file to lint: a file resolved by the typed analysis is the text its syntax tree
// was parsed from (the contents its cache key and analysis are of), the others are read.
type source struct {
	path string
	text []byte
	// sem is the file's semantic model when the caller built it (nil: lintFile builds one).
	sem *rsem.FileSemantic
	// changed: the text read is not the content fingerprinted.
	changed bool
}

func groupSources(files []string, typed *typedAnalysis, rewritten map[string]bool, contentKeys map[string]Key) ([]source, error) {
	out := make([]source, len(files))
	errs := make([]error, len(files))
	parallelFor(len(files), func(i int) {
		p := files[i]
		if typed != nil && !rewritten[p] {
			if f, why := typed.file(p); why == "" {
				out[i] = source{path: p, text: typed.tree(f).Text()}
				return
			}
		}
		text, err := os.ReadFile(p)
		if err != nil {
			errs[i] = err
			return
		}
		// A file rewritten by --fix is expected to differ from its fingerprint.
		out[i] = source{path: p, text: text, changed: !rewritten[p] && contentChanged(contentKeys, p, text)}
	})
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	return out, nil
}

// lintSourcesAfterPipeline is lintSources for the sources the pipelined lint did not lint:
// the results by group and source, the pipelined ones in their places; the first error in
// group and source order wins, as in lintSources.
func lintSourcesAfterPipeline(groups []*lintGroup, typed *typedAnalysis, sourcesOf [][]source, dirtyOf [][]int, pl *pipelinedLint) ([][]*fileLint, error) {
	if pl == nil {
		return lintSources(groups, typed, sourcesOf)
	}
	rest := make([][]source, len(groups))
	for gi, sources := range sourcesOf {
		for j, s := range sources {
			if _, _, ok := pl.result(gi, dirtyOf[gi][j], typed); !ok {
				rest[gi] = append(rest[gi], s)
			}
		}
	}
	linted, lintErrs := lintSourcesEach(groups, typed, rest)
	out := make([][]*fileLint, len(groups))
	for gi, sources := range sourcesOf {
		out[gi] = make([]*fileLint, len(sources))
		next := 0
		for j := range sources {
			r, err, ok := pl.result(gi, dirtyOf[gi][j], typed)
			if !ok {
				r, err = linted[gi][next], lintErrs[gi][next]
				next++
			}
			if err != nil {
				return nil, err
			}
			out[gi][j] = r
		}
	}
	return out, nil
}

// lintSources lints the sources of every group on GOMAXPROCS goroutines (one engine worker per
// goroutine and group): the results by group and source.
func lintSources(groups []*lintGroup, typed *typedAnalysis, sourcesOf [][]source) ([][]*fileLint, error) {
	results, errs := lintSourcesEach(groups, typed, sourcesOf)
	for _, es := range errs {
		for _, err := range es {
			if err != nil {
				return nil, err
			}
		}
	}
	return results, nil
}

// lintSourcesEach is lintSources with the error of each source.
func lintSourcesEach(groups []*lintGroup, typed *typedAnalysis, sourcesOf [][]source) ([][]*fileLint, [][]error) {
	type job struct{ g, i int }
	var jobs []job
	results := make([][]*fileLint, len(groups))
	errs := make([][]error, len(groups))
	for gi, sources := range sourcesOf {
		results[gi], errs[gi] = make([]*fileLint, len(sources)), make([]error, len(sources))
		for i := range sources {
			jobs = append(jobs, job{gi, i})
		}
	}
	var next atomic.Int64
	var wg sync.WaitGroup
	for range min(runtime.GOMAXPROCS(0), max(len(jobs), 1)) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			workers := make([]*lint.Worker, len(groups))
			for {
				n := int(next.Add(1) - 1)
				if n >= len(jobs) {
					return
				}
				j := jobs[n]
				g := groups[j.g]
				if workers[j.g] == nil {
					workers[j.g] = g.engine.NewWorker()
				}
				groupTyped := typed
				if !g.typed {
					groupTyped = nil
				}
				results[j.g][j.i], errs[j.g][j.i] = lintFile(workers[j.g], g.typed, groupTyped, sourcesOf[j.g][j.i])
			}
		}()
	}
	wg.Wait()
	return results, errs
}

// lintFile lints one file, with its semantic model in a type-resolution group (typedGroup):
// the issues in the engine's order and, when the semantic model is not used, why.
func lintFile(w *lint.Worker, typedGroup bool, typed *typedAnalysis, s source) (*fileLint, error) {
	r, err := lintFileOf(w, typedGroup, typed, s)
	if r != nil {
		r.changed = s.changed
	}
	return r, err
}

func lintFileOf(w *lint.Worker, typedGroup bool, typed *typedAnalysis, s source) (*fileLint, error) {
	plain := func(reason unavailable) (*fileLint, error) {
		issues, facts, err := w.LintText(s.path, s.text)
		if err != nil {
			return nil, err
		}
		return &fileLint{Issues: nonNil(issues), Facts: facts, Skipped: string(reason)}, nil
	}
	if !typedGroup {
		return plain("")
	}
	// Without a resolution (no session needed analysis) the file is in no compilation.
	if typed == nil {
		return plain(notInCompilation)
	}
	f, why := typed.file(s.path)
	if why != "" {
		return plain(why)
	}
	// The resolved tree is of the file as read; detekt lints LF-normalized text.
	if slices.Contains(s.text, '\r') {
		return plain("CR line separators")
	}
	// --fix of an earlier task rewrote the file: the resolution is of the old text.
	if !bytes.Equal(s.text, typed.tree(f).Text()) {
		return plain("rewritten by --fix of an earlier detekt task")
	}
	sem := s.sem
	if sem == nil {
		sem = typed.semantic(f)
		defer sem.Release()
	}
	issues, facts, err := w.LintTree(s.path, typed.tree(f), sem)
	if err != nil {
		return nil, err
	}
	return &fileLint{Issues: nonNil(issues), Facts: facts}, nil
}

// nonNil keeps an empty result an empty list in the cache JSON (the issue slices are fresh per
// file; their messages may be slices of the source text, which outlives the run).
func nonNil(issues []lint.Issue) []lint.Issue {
	if issues == nil {
		return []lint.Issue{}
	}
	return issues
}

// writeFixes applies the autocorrect edits of issues to the files and writes them back: the
// files written.
func writeFixes(sources []source, issues []lint.Issue) ([]string, error) {
	byPath := map[string][]*lint.Issue{}
	for i := range issues {
		if len(issues[i].Edits) > 0 {
			byPath[issues[i].Path] = append(byPath[issues[i].Path], &issues[i])
		}
	}
	var written []string
	for _, s := range sources {
		fileIssues := byPath[s.path]
		if len(fileIssues) == 0 {
			continue
		}
		fixed := lint.ApplyEdits(lint.NormalizeLineSeparators(s.text), fileIssues)
		if fixed == nil {
			continue
		}
		if err := lint.WriteCorrected(s.path, lint.RestoreLineSeparators(s.text, fixed)); err != nil {
			return written, err
		}
		written = append(written, s.path)
	}
	return written, nil
}
