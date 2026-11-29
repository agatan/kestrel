// Package cli is the Go port of the ktrs command line (crates/ktrs/src/lib.rs): the same
// commands, flags, exit codes and output contracts. Commands whose pipeline is not ported yet
// exit 2 with a reason on stderr (C5: a ktrs failure is never a silent pass).
package cli

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strings"
)

// Version is the ktrs version (`[workspace.package] version` of Cargo.toml; a test keeps them equal).
const Version = "0.2.0"

const usageText = `usage:
  ktrs --version

  ktrs check [project-dir] [--fix] [--types-only] [--format text|json|checkstyle]
      Type-check (kotlinc's diagnostics) and lint (detekt + ktlint, with type resolution) a
      Gradle project from its model (build/ktrs/model.json). ` + "`./gradlew ktrsCheck`" + ` (Gradle
      plugin ` + "`dev.ktrs`" + ` on the root project) runs the source generators (KSP, ...), exports
      the model and runs this; run ktrs check directly to re-check after edits. Custom rules:
      ktrs-rules.yml next to detekt.yml.
      --fix            write detekt/ktlint auto-corrections to the files
      --types-only     kotlinc's diagnostics only: skip the lint (alias --no-lint); the exit code
                       is kotlinc's verdict
      --format json    one JSON document on stdout (diagnostics and lint issues with file, line,
                       column, severity, factory/rule, message); progress stays on stderr
      --checkstyle     lint report in checkstyle XML (same as --format checkstyle)

  ktrs headers --compilation <model.json|compilation.json|compiler.args> [--task :module:compileKotlin] --out <dir>
      Experimental: emit JVM declaration headers from explicit compilation inputs.

  ktrs lint [--config detekt.yml] [--rules ktrs-rules.yml] [--build-upon-default-config[=true|false]]
            [--base dir] [--format text|checkstyle] [--auto-correct] [--detekt-version 1.23.8] <paths...>
      Lint files without a Gradle project (detekt's default config unless --config).
      --detekt-version 1.x reads the config as detekt 1.x with detekt-formatting does.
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
		return check(env, args[1:])
	case "lint", "headers":
		fmt.Fprintf(env.Stderr, "error: ktrs %s is not ported to Go yet (docs/GO_REWRITE.md); use the Rust ktrs\n", args[0])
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
	format    format
	fix       bool
	typesOnly bool
}

func check(env Env, args []string) int {
	var opts checkOptions
	dir := ""
	// A bad argument does not end the parsing: `--format json` may follow it.
	bad := false
	for i := 0; i < len(args); i++ {
		a := args[i]
		switch {
		case a == "--fix":
			opts.fix = true
		case a == "--types-only" || a == "--no-lint":
			opts.typesOnly = true
		case a == "--checkstyle":
			opts.format = formatCheckstyle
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
	// Every exit 2 of `--format json` still writes the document.
	notChecked := func(code int) int {
		if err := writeDocument(env.Stdout, opts.format, code); err != nil {
			fmt.Fprintf(env.Stderr, "error: the JSON report could not be written: %v\n", err)
		}
		return code
	}
	if bad {
		return notChecked(usage(env))
	}
	if opts.typesOnly && opts.fix {
		fmt.Fprintln(env.Stderr, "error: --fix needs the lint: it cannot be combined with --types-only")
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
	fmt.Fprintln(env.Stderr, "error: ktrs check is not ported to Go yet (docs/GO_REWRITE.md); use the Rust ktrs")
	return notChecked(2)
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

// document is the `--format json` contract of crates/ktrs/src/check_output.rs: field names and
// order are fixed; fields are only added.
type document struct {
	Version        string       `json:"version"`
	ExitCode       int          `json:"exitCode"`
	Summary        summary      `json:"summary"`
	Diagnostics    []diagnostic `json:"diagnostics"`
	Lint           []lintIssue  `json:"lint"`
	InternalErrors []string     `json:"internalErrors"`
}

type summary struct {
	Errors     int `json:"errors"`
	Warnings   int `json:"warnings"`
	LintIssues int `json:"lintIssues"`
	LintErrors int `json:"lintErrors"`
}

type diagnostic struct {
	Source           string `json:"source"`
	File             string `json:"file"`
	Line             uint32 `json:"line"`
	Column           uint32 `json:"column"`
	Severity         string `json:"severity"`
	Factory          string `json:"factory"`
	Message          string `json:"message"`
	FailsCompilation bool   `json:"failsCompilation"`
}

type lintIssue struct {
	Source        string `json:"source"`
	File          string `json:"file"`
	Line          uint32 `json:"line"`
	Column        uint32 `json:"column"`
	EndLine       uint32 `json:"endLine"`
	EndColumn     uint32 `json:"endColumn"`
	Severity      string `json:"severity"`
	Rule          string `json:"rule"`
	RuleSet       string `json:"ruleSet"`
	Message       string `json:"message"`
	AutoCorrected bool   `json:"autoCorrected"`
}

// writeDocument writes the JSON document in serde_json's pretty format (nothing in the other
// formats).
func writeDocument(w io.Writer, f format, exitCode int) error {
	if f != formatJSON {
		return nil
	}
	doc := document{Version: Version, ExitCode: exitCode, Diagnostics: []diagnostic{}, Lint: []lintIssue{}, InternalErrors: []string{}}
	enc := json.NewEncoder(w)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	return enc.Encode(doc)
}
