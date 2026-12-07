// Package cli is the Go port of the kestrel command line (crates/kestrel/src/lib.rs): the same
// commands, flags, exit codes and output contracts. Commands whose pipeline is not ported yet
// exit 2 with a reason on stderr (C5: a kestrel failure is never a silent pass); `kestrel check`
// type-checks and lints (internal/check), `kestrel lint` lints without type resolution.
package cli

import (
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/agatan/kestrel/internal/check"
	"github.com/agatan/kestrel/internal/lint"
)

// Version is the kestrel version (`[workspace.package] version` of Cargo.toml; a test keeps them equal).
const Version = "0.4.1"

const usageText = `usage:
  kestrel --version

  kestrel check [project-dir] [--fix] [--types-only] [--format text|json|checkstyle]
             [--builtin-rules LIST | --custom-only] [--baseline FILE] [--write-baseline FILE]
             [--fail-on-stale-baseline] [--base-ref GIT-REF] [--jdk-home DIR]
             [--explain-cache] [--no-stat-cache]
      Type-check (kotlinc's diagnostics) and lint (custom rules, with type resolution) a
      Gradle project from its model (build/kestrel/model.json). ` + "`./gradlew kestrelCheck`" + ` (Gradle
      plugin ` + "`dev.kestrel`" + ` on the root project) runs the source generators (KSP, ...), exports
      the model and runs this; run kestrel check directly to re-check after edits.
      Configuration lives in .kestrel/: config.yml (kestrel options and rule configuration),
      rules.yml (custom rules), baseline.json (suppressed findings). ` + "`kestrel migrate-detekt`" + `
      writes config.yml from an existing detekt.yml.
      --builtin-rules  the built-in rules that run (default: builtinRules of .kestrel/config.yml,
                       else none): all, detekt, ktlint, detekt-1.x / detekt-2.0-alpha.6 /
                       detekt-2.0-alpha.7 (detekt in that release's config dialect), rule sets
                       (potential-bugs), rules (style:MagicNumber), comma-separated, or none;
                       --custom-only is none
      --baseline       the baseline (default: .kestrel/baseline.json when it exists)
      --write-baseline write the lint findings to this baseline; they are not reported
      --fail-on-stale-baseline  baseline entries that suppressed no finding fail the run (exit 1;
                       also failOnStaleBaseline: true of .kestrel/config.yml); for full runs only
      --base-ref       compare with this git revision (origin/main, a commit): custom rules'
                       new:/changed: matchers and ctx.base see each file's version there
      --explain-cache  print on stderr the cache hits and why each missed session missed
                       (changed sources, classpath entries, upstream sessions, settings)
      --no-stat-cache  hash every input by content instead of trusting the size and modification
                       time recorded in the cache (the default when CI=true)
      --fix            write detekt/ktlint and custom rule auto-corrections to the files
                       (alias --auto-correct)
      --types-only     kotlinc's diagnostics only: skip the lint (alias --no-lint); the exit code
                       is kotlinc's verdict
      --format json    one JSON document on stdout (diagnostics and lint issues with file, line,
                       column, severity, factory/rule, message); progress stays on stderr
      --checkstyle     lint report in checkstyle XML (same as --format checkstyle): stdout is the
                       XML alone, kotlinc's diagnostics go to stderr
      --jdk-home       the JDK whose classes resolve java.* references (default: JAVA_HOME,
                       else the system's default JDK); without a JDK kestrel check exits 2
      Legacy detekt compatibility (run ` + "`kestrel migrate-detekt`" + ` to move to .kestrel/config.yml):
      without detekt tasks in the model kestrel lints the compilations' sources; with them it
      follows their detekt.yml under .kestrel/config.yml, and a kestrel-rules.yml next to a
      task's detekt.yml applies to that task. kestrel.yml and kestrel-rules.yml at the root are
      read when the .kestrel/ file is absent.
      --detekt-task    lint only these detekt tasks of the model, by name (detekt, detektMain)
                       or path (:app:detektMain), repeatable; the plain detekt task lints without
                       type resolution. Default: detektTasks of .kestrel/config.yml, else every
                       task with a classpath (or every task if none has one)
      --detekt-config  the detekt config of every linted task (configures the custom rules too)
      --baseline, --write-baseline  also read and write detekt's XML baseline (a .xml path)

  kestrel lint [--base dir] [--rules kestrel-rules.yml] [--builtin-rules LIST | --custom-only]
            [--baseline FILE] [--write-baseline FILE] [--fail-on-stale-baseline]
            [--base-ref GIT-REF] [--format text|checkstyle] [--auto-correct] [--] <paths...>
      Lint files without a Gradle project: the custom rules, plus the built-in rules
      --builtin-rules (or builtinRules of .kestrel/config.yml in the base directory) selects,
      configured by .kestrel/config.yml over detekt's default config.
      --base dir is the project directory (path filters are relative to it; .kestrel/ is
      looked up there: config.yml (kestrel options, rule configuration, excludes), rules.yml,
      baseline.json);
      --base-ref compares with a git revision (custom rules' new:/changed:, ctx.base).
      --baseline reads a baseline (default: .kestrel/baseline.json when it exists): its findings
      are not reported;
      --write-baseline writes the findings to one; --fail-on-stale-baseline fails the run
      (exit 1) on baseline entries that suppressed no finding.
      The config dialect is that of a detekt-1.x / detekt-2.0-alpha.6 / detekt-2.0-alpha.7
      preset of builtinRules (default: 2.0.0-alpha.6).
      Legacy detekt compatibility (run ` + "`kestrel migrate-detekt`" + ` to move to .kestrel/config.yml):
      --config detekt.yml  a detekt config under .kestrel/config.yml
      --build-upon-default-config[=true|false]  detekt's flag of the same name
      --detekt-version 1.23.8  the config dialect (over builtinRules' preset and the legacy
                       detektVersion key of .kestrel/config.yml)
      --baseline, --write-baseline  also read and write detekt's XML baseline (a .xml path)

  kestrel migrate-detekt --from detekt.yml [--from FILE...] [--detekt-version VERSION]
            [--out .kestrel/config.yml] [--dry-run] [--force]
      Write a .kestrel/config.yml from detekt configs (later --from files override earlier
      ones), so kestrel check and kestrel lint need no detekt.yml: builtinRules from the rule
      sets detekt runs (not those with active: false; ktlint when the config has its rule set),
      the rule sets' and rules' configuration as written. Left out, and reported on stderr:
      detekt-only sections (config, processors, reports; build but for 1.x), rule sets of
      detekt plugins (kept as comments: port them to .kestrel/rules.yml; a rule set of
      .kestrel/rules.yml is carried over), unknown rules. The file is read back before it is
      written.
      --detekt-version  the detekt release of the config (1.23.8, 2.0.0-alpha.6,
                        2.0.0-alpha.7): written as its builtinRules preset (detekt-1.x,
                        detekt-2.0-alpha.6, detekt-2.0-alpha.7); rule sets detekt does not
                        run keep active: false
      --out             the file to write (default .kestrel/config.yml); an existing file is
                        kept unless --force
      --dry-run         print the config on stdout instead of writing it
`

// Env is the process boundary: arguments without the program name, and the output streams.
type Env struct {
	Args   []string
	Stdout io.Writer
	Stderr io.Writer
}

// Run executes one kestrel command and returns the process exit code.
func Run(env Env) int {
	args := env.Args
	if len(args) == 0 {
		return usage(env)
	}
	switch args[0] {
	case "--version", "-V", "version":
		if len(args) == 1 {
			fmt.Fprintf(env.Stdout, "kestrel %s\n", Version)
			return 0
		}
	case "check":
		return checkCommand(env, args[1:])
	case "lint":
		return lintCommand(env, args[1:])
	case "migrate-detekt":
		return migrateDetektCommand(env, args[1:])
	case "headers":
		fmt.Fprintf(env.Stderr, "error: kestrel %s is not available in this version (the experimental command of the former Rust implementation, docs/GO_REWRITE.md)\n", args[0])
		return 2
	}
	return usage(env)
}

func usage(env Env) int {
	io.WriteString(env.Stderr, usageText)
	return 2
}

type format int

const (
	formatText format = iota
	formatCheckstyle
	formatJSON
)

func parseFormat(name string) (format, bool) {
	switch name {
	case "text":
		return formatText, true
	case "checkstyle":
		return formatCheckstyle, true
	case "json":
		return formatJSON, true
	}
	return 0, false
}

type checkOptions struct {
	format      format
	fix         bool
	typesOnly   bool
	detektTasks []string
	// baseRef is --base-ref (nil: not given).
	baseRef *string
	jdkHome string
	// builtinRules is --builtin-rules (--custom-only: none; nil: .kestrel/config.yml's).
	builtinRules  *lint.BuiltinRules
	detektConfig  string
	baseline      string
	writeBaseline string
	failOnStale   bool
	explainCache  bool
	noStatCache   bool
}

func checkCommand(env Env, args []string) int {
	var opts checkOptions
	dir := ""
	// A bad argument does not end the parsing: `--format json` may follow it.
	bad := false
	// badSelector: a malformed --detekt-task or --builtin-rules value, already reported.
	badSelector := false
	builtinRules := ""
	for i := 0; i < len(args); i++ {
		a := args[i]
		switch {
		case a == "--fix" || a == "--auto-correct":
			opts.fix = true
		case a == "--types-only" || a == "--no-lint":
			opts.typesOnly = true
		case a == "--checkstyle":
			opts.format = formatCheckstyle
		case a == "--detekt-task" || strings.HasPrefix(a, "--detekt-task="):
			v, ok := strings.CutPrefix(a, "--detekt-task=")
			if !ok {
				if i+1 >= len(args) {
					bad = true
					continue
				}
				i++
				v = args[i]
			}
			tasks, err := check.ParseDetektTaskSelectors(v)
			if err != nil {
				fmt.Fprintf(env.Stderr, "error: --detekt-task: %v\n", err)
				badSelector = true
				continue
			}
			opts.detektTasks = append(opts.detektTasks, tasks...)
		case a == "--base-ref" || strings.HasPrefix(a, "--base-ref="):
			v, ok := strings.CutPrefix(a, "--base-ref=")
			if !ok {
				if i+1 >= len(args) {
					bad = true
					continue
				}
				i++
				v = args[i]
			}
			opts.baseRef = &v
		case a == "--jdk-home" || strings.HasPrefix(a, "--jdk-home="):
			v, ok := strings.CutPrefix(a, "--jdk-home=")
			if !ok {
				// A flag is not a directory: `--jdk-home --format json` leaves --format to parse.
				if i+1 >= len(args) || strings.HasPrefix(args[i+1], "-") {
					bad = true
					continue
				}
				i++
				v = args[i]
			}
			if v == "" {
				bad = true
				continue
			}
			opts.jdkHome = v
		case a == "--custom-only":
			opts.builtinRules = &lint.BuiltinRules{}
		case a == "--fail-on-stale-baseline":
			opts.failOnStale = true
		case a == "--explain-cache":
			opts.explainCache = true
		case a == "--no-stat-cache":
			opts.noStatCache = true
		case flagValue(args, &i, "--builtin-rules", &builtinRules, &bad):
			if builtinRules == "" {
				continue
			}
			sel, err := lint.ParseBuiltinRules(builtinRules)
			if err != nil {
				fmt.Fprintf(env.Stderr, "error: --builtin-rules: %v\n", err)
				badSelector = true
				continue
			}
			opts.builtinRules = &sel
		case flagValue(args, &i, "--detekt-config", &opts.detektConfig, &bad),
			flagValue(args, &i, "--baseline", &opts.baseline, &bad),
			flagValue(args, &i, "--write-baseline", &opts.writeBaseline, &bad):
		case a == "--format":
			f, ok := formatType(args, &i)
			if ok {
				opts.format = f
			} else {
				bad = true
			}
		case strings.HasPrefix(a, "--format="):
			if f, ok := parseFormat(strings.TrimPrefix(a, "--format=")); ok {
				opts.format = f
			} else {
				bad = true
			}
		case strings.HasPrefix(a, "-"):
			bad = true
		case dir == "":
			dir = a
		default:
			bad = true
		}
	}
	checkFormat := map[format]check.Format{formatText: check.FormatText, formatCheckstyle: check.FormatCheckstyle, formatJSON: check.FormatJSON}[opts.format]
	// Every exit 2 of `--format json` still writes the document.
	notChecked := func(code int) int {
		check.NewOutput(checkFormat, Version, env.Stdout, env.Stderr).Finish(code, env.Stderr)
		return code
	}
	if bad {
		return notChecked(usage(env))
	}
	if badSelector {
		return notChecked(2)
	}
	if opts.typesOnly && opts.fix {
		fmt.Fprintln(env.Stderr, "error: --fix needs the lint: it cannot be combined with --types-only")
		return notChecked(2)
	}
	if opts.typesOnly && len(opts.detektTasks) > 0 {
		fmt.Fprintln(env.Stderr, "error: --detekt-task selects what to lint: it cannot be combined with --types-only")
		return notChecked(2)
	}
	if opts.baseRef != nil && *opts.baseRef == "" {
		// As kestrel lint: an empty revision is an error, not "no base".
		fmt.Fprintln(env.Stderr, `error: --base-ref "": not a git revision`)
		return notChecked(2)
	}
	if opts.typesOnly && opts.baseRef != nil {
		fmt.Fprintln(env.Stderr, "error: --base-ref is for the lint's custom rules: it cannot be combined with --types-only")
		return notChecked(2)
	}
	if opts.typesOnly && (opts.builtinRules != nil || opts.detektConfig != "" || opts.baseline != "" || opts.writeBaseline != "" || opts.failOnStale) {
		fmt.Fprintln(env.Stderr, "error: --builtin-rules, --custom-only, --detekt-config and the baseline options are for the lint: they cannot be combined with --types-only")
		return notChecked(2)
	}
	if opts.typesOnly && opts.format == formatCheckstyle {
		fmt.Fprintln(env.Stderr, "error: the checkstyle format reports lint issues only: it cannot be combined with --types-only")
		return notChecked(2)
	}
	if dir == "" {
		dir = "."
	}
	model := joinPath(dir, "build/kestrel/model.json")
	// Rust's `Path::exists()` is false on any metadata error (ENOTDIR for `check /dev/null`,
	// EACCES, ...), and the Rust kestrel then reports the model as missing; the same message here
	// keeps the two CLIs byte-identical. The reason is still visible: the path is printed.
	if _, err := os.Stat(model); err != nil {
		fmt.Fprintf(env.Stderr, "error: %s does not exist: export it with `./gradlew kestrelCheck` (Gradle plugin `dev.kestrel`) "+
			"(runs the source generators, writes the model and runs kestrel check)\n", model)
		return notChecked(2)
	}
	baseRef := ""
	if opts.baseRef != nil {
		baseRef = *opts.baseRef
	}
	return check.Run(dir, check.Options{Format: checkFormat, Fix: opts.fix, TypesOnly: opts.typesOnly, DetektTasks: opts.detektTasks, BaseRef: baseRef, JdkHome: opts.jdkHome,
		BuiltinRules: opts.builtinRules, DetektConfig: opts.detektConfig, Baseline: opts.baseline, WriteBaseline: opts.writeBaseline, FailOnStaleBaseline: opts.failOnStale, ExplainCache: opts.explainCache,
		NoStatCache: opts.noStatCache || os.Getenv("CI") == "true", Version: Version}, env.Stdout, env.Stderr)
}

// joinPath is Rust's `Path::join` for a relative tail: unlike filepath.Join it does not clean,
// so `.` stays `./build/...` in messages, as the Rust kestrel prints it.
func joinPath(dir, tail string) string {
	if dir == "" || strings.HasSuffix(dir, "/") {
		return dir + tail
	}
	return dir + "/" + tail
}

// flagValue matches the flag name at args[*i], as `name VALUE` or `name=VALUE`, and stores the
// value in dst. A missing or empty value (`name ""` as `name=`), or a flag in its place, sets bad (the flag still
// matched: `--baseline --format json` leaves --format to parse).
func flagValue(args []string, i *int, name string, dst *string, bad *bool) bool {
	a := args[*i]
	if v, ok := strings.CutPrefix(a, name+"="); ok {
		*dst = v
		*bad = *bad || v == ""
		return true
	}
	if a != name {
		return false
	}
	if *i+1 >= len(args) || strings.HasPrefix(args[*i+1], "-") {
		*bad = true
		return true
	}
	*i++
	*dst = args[*i]
	*bad = *bad || *dst == ""
	return true
}

// formatType consumes the value of `--format` (Rust: `it.next().and_then(Format::parse)`).
func formatType(args []string, i *int) (format, bool) {
	if *i+1 >= len(args) {
		return 0, false
	}
	*i++
	return parseFormat(args[*i])
}
