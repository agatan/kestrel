package harness

// Declaration statuses after STATUS: the Go form of `kestrel-oracle statuses`
// (crates/kestrel_oracle/src/scope_dump.rs).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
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
