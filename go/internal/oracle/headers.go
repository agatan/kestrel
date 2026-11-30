package oracle

// Header-phase diagnostics: the Go form of `ktrs-oracle header-diagnostics`
// (crates/ktrs_oracle/src/scope_dump.rs).

import (
	"fmt"
	"os"
	"regexp"
	"strings"
	"time"

	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
)

var severityNames = [...]string{resolver.SeverityWarning: "Warning", resolver.SeverityFixedWarning: "FixedWarning", resolver.SeverityError: "Error"}

func escapeArg(a string) string {
	return strings.ReplaceAll(strings.ReplaceAll(a, `\`, `\\`), "\n", `\n`)
}

// r13 rewrites the Rust rendering of error types with a constant reason (a Debug dump of its
// internal diagnostic) to upstream's reason (R13 of docs/GO_REWRITE.md).
var r13 = []struct {
	re   *regexp.Regexp
	with string
}{
	{regexp.MustCompile(`\?\?\? \(WrongNumberOfTypeArguments \{ desired: \d+, symbol: ClassSymbol\(\d+\), source: Source \{[^}]*\}, on_list: \w+ \}: [^)]*\)`), "??? (Wrong number of type arguments)"},
	{regexp.MustCompile(`\?\?\? \(TypeArgumentsForOuterClassWhenNestedReferenced \{ part_source: Source \{[^}]*\} \}: [^)]*\)`),
		"??? (Type arguments for outer class are redundant when nested class is referenced)"},
	// Without a constant reason Go keeps the diagnostic kind and the qualifier, without the node ids.
	{regexp.MustCompile(`\?\?\? \(UnexpectedTypeArguments \{ part_source: Source \{[^}]*\} \}: ([^)]*)\)`), "??? (UnexpectedTypeArguments: $1)"},
	{regexp.MustCompile(`\?\?\? \(Ambiguity\(\[[^\]]*\]\): ([^)]*)\)`), "??? (Ambiguity: $1)"},
	{regexp.MustCompile(`\?\?\? \(OuterClassArgumentsRequired\(ClassSymbol\(\d+\)\): [^)]*\)`), "??? (Type arguments should be specified for an outer class)"},
}

func normalizeRustHeaderDump(s string) string {
	for _, x := range r13 {
		s = x.re.ReplaceAllString(s, x.with)
	}
	return s
}

// HeaderDiagnosticsOf renders the header diagnostics of one file as a single-file module.
func HeaderDiagnosticsOf(classpath []string, file string) (string, error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return "", err
	}
	return headerDiagnosticsOfText(classpath, file, text)
}

func headerDiagnosticsOfText(classpath []string, file string, text []byte) (string, error) {
	var b strings.Builder
	b.WriteString("== " + file + "\n")
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: file, Text: string(text)}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle})
	if err != nil {
		return "", fmt.Errorf("%s: %w", file, err)
	}
	diags, panicked := runHeaderPhasesRecovering(p)
	if panicked != nil {
		b.WriteString("panic\n")
		return b.String(), &HeaderPanic{File: file, Value: panicked}
	}
	for _, d := range diags {
		rng := "- -"
		if d.HasRange {
			rng = fmt.Sprintf("%d %d", d.Start, d.End)
		}
		args := make([]string, len(d.Args))
		for i, a := range d.Args {
			args[i] = escapeArg(a)
		}
		fmt.Fprintf(&b, "%s %s %s [%s]\n", d.Factory, rng, severityNames[d.Severity], strings.Join(args, "|"))
	}
	return b.String(), nil
}

// runHeaderPhasesRecovering mirrors the Rust dump's catch_unwind: a panicking file renders as
// "panic" (the panic is reported to the caller, never swallowed silently).
func runHeaderPhasesRecovering(p *resolver.MemoryProject) (diags []resolver.RangedDiagnostic, panicked any) {
	defer func() { panicked = recover() }()
	return p.RunHeaderPhases(), nil
}

// HeaderPanic is a file whose header phases panicked (rendered as "panic", like the Rust
// dump's catch_unwind).
type HeaderPanic struct {
	File  string
	Value any
}

func (p *HeaderPanic) Error() string { return fmt.Sprintf("%s: panic: %v", p.File, p.Value) }

// HeaderDiagnosticsDump is the Go form of `ktrs-oracle header-diagnostics`, with the files
// whose phases panicked.
func HeaderDiagnosticsDump(classpath, files []string) (string, []*HeaderPanic, error) {
	var b strings.Builder
	var panics []*HeaderPanic
	for _, f := range files {
		s, err := HeaderDiagnosticsOf(classpath, f)
		if p, ok := err.(*HeaderPanic); ok {
			panics = append(panics, p)
		} else if err != nil {
			return "", nil, err
		}
		b.WriteString(s)
	}
	return b.String(), panics, nil
}

// CompareHeaderDiagnostics dumps the files in Go and in the Rust oracle: the number of blocks
// and the mismatching blocks (Go, Rust) by header.
func CompareHeaderDiagnostics(oracle, dir string, classpath, files []string) (int, map[string][2]string, []*HeaderPanic, error) {
	goDump, panics, err := HeaderDiagnosticsDump(classpath, files)
	if err != nil {
		return 0, nil, nil, err
	}
	cp, err := writeLines(dir, "header-classpath.txt", classpath)
	if err != nil {
		return 0, nil, nil, err
	}
	fl, err := writeLines(dir, "header-files.txt", files)
	if err != nil {
		return 0, nil, nil, err
	}
	out, err := run(oracle, "header-diagnostics", cp, fl)
	if err != nil {
		return 0, nil, nil, fmt.Errorf("header-diagnostics: %w", err)
	}
	goBlocks, rust := splitLibraryDump(goDump), splitLibraryDump(normalizeRustHeaderDump(string(out)))
	bad := map[string][2]string{}
	for k, g := range goBlocks {
		if rust[k] != g {
			bad[k] = [2]string{g, rust[k]}
		}
	}
	for k, r := range rust {
		if _, ok := goBlocks[k]; !ok {
			bad[k] = [2]string{"", r}
		}
	}
	return len(goBlocks), bad, panics, nil
}

// HeaderBench times the header diagnostics dump of the files in the Rust oracle (one process)
// and in Go (this process, cold caches for the files; the library is loaded once in both).
func HeaderBench(oracle string, classpath, files []string) (rust, goTime time.Duration, err error) {
	return benchDump(oracle, "header-diagnostics", classpath, files, func() error {
		_, _, err := HeaderDiagnosticsDump(classpath, files)
		return err
	})
}

// StatusBench times the statuses dump (header phases and STATUS) like HeaderBench.
func StatusBench(oracle string, classpath, files []string) (rust, goTime time.Duration, err error) {
	return benchDump(oracle, "statuses", classpath, files, func() error {
		for _, f := range files {
			if _, err := StatusesOf(classpath, f); err != nil {
				if _, ok := err.(*HeaderPanic); !ok {
					return err
				}
			}
		}
		return nil
	})
}

func benchDump(oracle, subcommand string, classpath, files []string, goDump func() error) (rust, goTime time.Duration, err error) {
	dir, err := os.MkdirTemp("", "ktrs-header-bench-*")
	if err != nil {
		return 0, 0, err
	}
	defer os.RemoveAll(dir)
	cp, err := writeLines(dir, "classpath.txt", classpath)
	if err != nil {
		return 0, 0, err
	}
	fl, err := writeLines(dir, "files.txt", files)
	if err != nil {
		return 0, 0, err
	}
	start := time.Now()
	if _, err := run(oracle, subcommand, cp, fl); err != nil {
		return 0, 0, err
	}
	rust = time.Since(start)
	start = time.Now()
	if err := goDump(); err != nil {
		return 0, 0, err
	}
	return rust, time.Since(start), nil
}
