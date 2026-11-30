package oracle

// Header checkers: the Go form of `ktrs-oracle header-checkers`
// (crates/ktrs_oracle/src/scope_dump.rs), restricted to the factories of the ported checkers.

import (
	"fmt"
	"os"
	"slices"
	"strings"

	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/checkers"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
)

func renderDiagnostic(p *resolver.MemoryProject, d resolver.Diagnostic) string {
	rng := "- -"
	if s, e, ok := d.Range(p.Trees[d.File.Idx()]); ok {
		rng = fmt.Sprintf("%d %d", s, e)
	}
	args := make([]string, len(d.Args))
	for i, a := range d.Args {
		args[i] = escapeArg(a)
	}
	return fmt.Sprintf("%s %s %s [%s]\n", d.Factory, rng, severityNames[d.Severity], strings.Join(args, "|"))
}

func checkRecovering(p *resolver.MemoryProject) (diags []resolver.Diagnostic, panicked any) {
	defer func() { panicked = recover() }()
	resolver.RunHeaderPhasesSequential(p.Resolver)
	resolver.RunStatusPhaseSequential(p.Resolver)
	return checkers.CheckFileCheckersOnly(checkers.FileInput{R: p.Resolver, Session: 0, FileIdx: 0, Tree: p.Trees[0], Bodies: checkers.NoBodies{}}, checkers.JVM), nil
}

// HeaderCheckersOf renders the header checker diagnostics of one file as a single-file module.
func HeaderCheckersOf(classpath []string, file string) (string, error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return "", err
	}
	var b strings.Builder
	b.WriteString("== " + file + "\n")
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: file, Text: string(text)}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle})
	if err != nil {
		return "", fmt.Errorf("%s: %w", file, err)
	}
	diags, v := checkRecovering(p)
	if v != nil {
		b.WriteString("panic\n")
		return b.String(), &HeaderPanic{File: file, Value: v}
	}
	lines := make([]string, len(diags))
	for i, d := range diags {
		lines[i] = renderDiagnostic(p, d)
	}
	slices.Sort(lines)
	for _, l := range lines {
		b.WriteString(l)
	}
	return b.String(), nil
}

// keepPortedFactories keeps the header lines and the diagnostics of ported factories.
func keepPortedFactories(dump string) string {
	var b strings.Builder
	for _, l := range strings.SplitAfter(dump, "\n") {
		if l == "" {
			continue
		}
		f, _, _ := strings.Cut(l, " ")
		if strings.HasPrefix(l, "== ") || l == "panic\n" || slices.Contains(checkers.PortedFactories, f) {
			b.WriteString(l)
		}
	}
	return b.String()
}

// RustCheckerPanics counts the files of the last CompareHeaderCheckers whose Rust checkers
// panicked: the Rust header-only mode runs checkers that need implicit return types
// (IMPLICIT_TYPES is not run), so these files are not compared.
var RustCheckerPanics int

// CompareHeaderCheckers dumps the files in Go and in the Rust oracle (ported factories only):
// the number of compared blocks, the mismatching blocks (Go, Rust) and the Go panics. Files
// whose Rust checkers panicked are skipped (RustCheckerPanics).
func CompareHeaderCheckers(oracle, dir string, classpath, files []string) (int, map[string][2]string, []*HeaderPanic, error) {
	var b strings.Builder
	var panics []*HeaderPanic
	for _, f := range files {
		s, err := HeaderCheckersOf(classpath, f)
		if p, ok := err.(*HeaderPanic); ok {
			panics = append(panics, p)
		} else if err != nil {
			return 0, nil, nil, err
		}
		b.WriteString(s)
	}
	cp, err := writeLines(dir, "checker-classpath.txt", classpath)
	if err != nil {
		return 0, nil, nil, err
	}
	fl, err := writeLines(dir, "checker-files.txt", files)
	if err != nil {
		return 0, nil, nil, err
	}
	out, err := run(oracle, "header-checkers", cp, fl)
	if err != nil {
		return 0, nil, nil, fmt.Errorf("header-checkers: %w", err)
	}
	goBlocks := splitLibraryDump(keepPortedFactories(b.String()))
	rust := splitLibraryDump(keepPortedFactories(normalizeRustHeaderDump(string(out))))
	RustCheckerPanics = 0
	for k, r := range rust {
		if strings.HasSuffix(r, "\npanic\n") {
			if _, ok := goBlocks[k]; ok && !strings.HasSuffix(goBlocks[k], "\npanic\n") {
				delete(goBlocks, k)
				delete(rust, k)
				RustCheckerPanics++
			}
		}
	}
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
