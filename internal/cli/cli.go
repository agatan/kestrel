// Package cli is the Go port of the ktrs command line (crates/ktrs/src/lib.rs): the same
// commands, flags, exit codes and output contracts. Commands whose pipeline is not ported yet
// exit 2 with a reason on stderr (C5: a ktrs failure is never a silent pass); `ktrs check`
// type-checks and lints (internal/check), `ktrs lint` lints without type resolution.
package cli

import (
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/agatan/ktrs/internal/check"
)

// Version is the ktrs version (`[workspace.package] version` of Cargo.toml; a test keeps them equal).
const Version = "0.2.0"

const usageText = `usage:
  ktrs --version

  ktrs check [project-dir] [--fix] [--types-only] [--format text|json|checkstyle]
             [--detekt-task NAME[,NAME...]] [--base-ref GIT-REF] [--jdk-home DIR]
      Type-check (kotlinc's diagnostics) and lint (detekt + ktlint, with type resolution) a
      Gradle project from its model (build/ktrs/model.json). ` + "`./gradlew ktrsCheck`" + ` (Gradle
      plugin ` + "`dev.ktrs`" + ` on the root project) runs the source generators (KSP, ...), exports
      the model and runs this; run ktrs check directly to re-check after edits. Custom rules:
      ktrs-rules.yml next to detekt.yml.
      --fix            write detekt/ktlint and custom rule auto-corrections to the files
                       (alias --auto-correct)
      --types-only     kotlinc's diagnostics only: skip the lint (alias --no-lint); the exit code
                       is kotlinc's verdict
      --format json    one JSON document on stdout (diagnostics and lint issues with file, line,
                       column, severity, factory/rule, message); progress stays on stderr
      --checkstyle     lint report in checkstyle XML (same as --format checkstyle)
      --detekt-task    lint only these detekt tasks of the model, by name (detekt, detektMain)
                       or path (:app:detektMain), repeatable, to match what CI runs; the plain
                       detekt task lints without type resolution. Default: detektTasks of
                       ktrs.yml, else every task with a classpath (or every task if none has one)
      --base-ref       compare with this git revision (origin/main, a commit): custom rules'
                       new:/changed: matchers and ctx.base see each file's version there
      --jdk-home       the JDK whose classes resolve java.* references (default: JAVA_HOME,
                       else the system's default JDK); without a JDK ktrs check exits 2

  ktrs lint [--config detekt.yml] [--rules ktrs-rules.yml] [--build-upon-default-config[=true|false]]
            [--base dir] [--baseline baseline.xml] [--format text|checkstyle] [--auto-correct]
            [--detekt-version 1.23.8] [--base-ref GIT-REF] [--] <paths...>
      Lint files without a Gradle project (detekt's default config unless --config).
      --base dir is the project directory (path filters are relative to it; detekt.yml and
      ktrs-rules.yml are looked up there);
      --base-ref compares with a git revision (custom rules' new:/changed:, ctx.base).
      --baseline reads a detekt baseline: its findings are not reported.
      --detekt-version 1.x reads the config as detekt 1.x with detekt-formatting does;
      2.0.0-alpha.7 (and later 2.x) uses that release's defaults and rule sets (default:
      2.0.0-alpha.6).
`

// Env is the process boundary: arguments without the program name, and the output streams.
type Env struct {
	Args   []string
	Stdout io.Writer
	Stderr io.Writer
}

// Run executes one ktrs command and returns the process exit code.
func Run(env Env) int {
	args := env.Args
	if len(args) == 0 {
		return usage(env)
	}
	switch args[0] {
	case "--version", "-V", "version":
		if len(args) == 1 {
			fmt.Fprintf(env.Stdout, "ktrs %s\n", Version)
			return 0
		}
	case "check":
		return checkCommand(env, args[1:])
	case "lint":
		return lintCommand(env, args[1:])
	case "headers":
		fmt.Fprintf(env.Stderr, "error: ktrs %s is not available in this version (the experimental command of the former Rust implementation, docs/GO_REWRITE.md)\n", args[0])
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
}

func checkCommand(env Env, args []string) int {
	var opts checkOptions
	dir := ""
	// A bad argument does not end the parsing: `--format json` may follow it.
	bad := false
	// badSelector: a malformed --detekt-task value, already reported.
	badSelector := false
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
		check.NewOutput(checkFormat, Version, env.Stdout).Finish(code, env.Stderr)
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
		// As ktrs lint: an empty revision is an error, not "no base".
		fmt.Fprintln(env.Stderr, `error: --base-ref "": not a git revision`)
		return notChecked(2)
	}
	if opts.typesOnly && opts.baseRef != nil {
		fmt.Fprintln(env.Stderr, "error: --base-ref is for the lint's custom rules: it cannot be combined with --types-only")
		return notChecked(2)
	}
	if opts.typesOnly && opts.format == formatCheckstyle {
		fmt.Fprintln(env.Stderr, "error: the checkstyle format reports lint issues only: it cannot be combined with --types-only")
		return notChecked(2)
	}
	if dir == "" {
		dir = "."
	}
	model := joinPath(dir, "build/ktrs/model.json")
	// Rust's `Path::exists()` is false on any metadata error (ENOTDIR for `check /dev/null`,
	// EACCES, ...), and the Rust ktrs then reports the model as missing; the same message here
	// keeps the two CLIs byte-identical. The reason is still visible: the path is printed.
	if _, err := os.Stat(model); err != nil {
		fmt.Fprintf(env.Stderr, "error: %s does not exist: export it with `./gradlew ktrsCheck` (Gradle plugin `dev.ktrs`) "+
			"(runs the source generators, writes the model and runs ktrs check)\n", model)
		return notChecked(2)
	}
	baseRef := ""
	if opts.baseRef != nil {
		baseRef = *opts.baseRef
	}
	return check.Run(dir, check.Options{Format: checkFormat, Fix: opts.fix, TypesOnly: opts.typesOnly, DetektTasks: opts.detektTasks, BaseRef: baseRef, JdkHome: opts.jdkHome, Version: Version}, env.Stdout, env.Stderr)
}

// joinPath is Rust's `Path::join` for a relative tail: unlike filepath.Join it does not clean,
// so `.` stays `./build/...` in messages, as the Rust ktrs prints it.
func joinPath(dir, tail string) string {
	if dir == "" || strings.HasSuffix(dir, "/") {
		return dir + tail
	}
	return dir + "/" + tail
}

// formatType consumes the value of `--format` (Rust: `it.next().and_then(Format::parse)`).
func formatType(args []string, i *int) (format, bool) {
	if *i+1 >= len(args) {
		return 0, false
	}
	*i++
	return parseFormat(args[*i])
}
