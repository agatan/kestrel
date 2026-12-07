package harness

// Header-phase diagnostics: the Go form of `kestrel-oracle header-diagnostics`
// (crates/kestrel_oracle/src/scope_dump.rs).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/resolver"
)

var severityNames = [...]string{resolver.SeverityWarning: "Warning", resolver.SeverityFixedWarning: "FixedWarning", resolver.SeverityError: "Error"}

func escapeArg(a string) string {
	return strings.ReplaceAll(strings.ReplaceAll(a, `\`, `\\`), "\n", `\n`)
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
