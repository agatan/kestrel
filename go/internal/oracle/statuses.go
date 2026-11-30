package oracle

// Declaration statuses after STATUS: the Go form of `ktrs-oracle statuses`
// (crates/ktrs_oracle/src/scope_dump.rs).

import (
	"fmt"
	"os"
	"strings"

	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

func renderStatus(c *sema.Once[sema.Status]) string {
	s, ok := c.Get()
	if !ok {
		return "-"
	}
	return fmt.Sprintf("%d %d %x", s.Visibility, s.Modality, s.Flags)
}

func runStatusRecovering(p *resolver.MemoryProject) (panicked any) {
	defer func() { panicked = recover() }()
	resolver.RunHeaderPhasesSequential(p.Resolver)
	resolver.RunStatusPhaseSequential(p.Resolver)
	return nil
}

// StatusesOf renders the statuses of one file's declarations as a single-file module.
func StatusesOf(classpath []string, file string) (string, error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return "", err
	}
	return statusesOfText(classpath, file, text)
}

func statusesOfText(classpath []string, file string, text []byte) (string, error) {
	var b strings.Builder
	b.WriteString("== " + file + "\n")
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: file, Text: string(text)}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle})
	if err != nil {
		return "", fmt.Errorf("%s: %w", file, err)
	}
	if v := runStatusRecovering(p); v != nil {
		b.WriteString("panic\n")
		return b.String(), &HeaderPanic{File: file, Value: v}
	}
	for _, s := range p.Resolver.Sessions {
		for _, syms := range s.Sources.FileSymbols {
			for i, d := range syms.DeclSymbols {
				switch d.Kind {
				case resolver.DeclClass:
					fmt.Fprintf(&b, "%d %s\n", i, renderStatus(&d.Class.Data().Status))
				case resolver.DeclCallable:
					fmt.Fprintf(&b, "%d %s\n", i, renderStatus(&d.Callable.Data().Status))
					if a, ok := d.Callable.Data().Accessors.Get(); ok {
						for _, x := range []struct {
							tag string
							s   sema.CallableSymbol
						}{{"get", a.Getter}, {"set", a.Setter}, {"field", a.BackingField}} {
							if x.s != 0 {
								fmt.Fprintf(&b, "%d.%s %s\n", i, x.tag, renderStatus(&x.s.Data().Status))
							}
						}
					}
				}
			}
		}
	}
	return b.String(), nil
}

// CompareStatuses dumps the files in Go and in the Rust oracle: the number of blocks, the
// mismatching blocks (Go, Rust) by header and the Go panics.
func CompareStatuses(oracle, dir string, classpath, files []string) (int, map[string][2]string, []*HeaderPanic, error) {
	var b strings.Builder
	var panics []*HeaderPanic
	for _, f := range files {
		s, err := StatusesOf(classpath, f)
		if p, ok := err.(*HeaderPanic); ok {
			panics = append(panics, p)
		} else if err != nil {
			return 0, nil, nil, err
		}
		b.WriteString(s)
	}
	cp, err := writeLines(dir, "status-classpath.txt", classpath)
	if err != nil {
		return 0, nil, nil, err
	}
	fl, err := writeLines(dir, "status-files.txt", files)
	if err != nil {
		return 0, nil, nil, err
	}
	out, err := run(oracle, "statuses", cp, fl)
	if err != nil {
		return 0, nil, nil, fmt.Errorf("statuses: %w", err)
	}
	goBlocks, rust := splitLibraryDump(b.String()), splitLibraryDump(string(out))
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
