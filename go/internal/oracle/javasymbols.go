package oracle

import (
	"slices"

	"github.com/agatan/ktrs/go/internal/java"
	"github.com/agatan/ktrs/go/internal/resolve/providers"
	"strings"

	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/resolve/library"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// JavaSymbolProviders are the library session of a classpath with the Java facade, as
// `ktrs-oracle java-symbols` builds it (the Rust oracle's options, R5).
type JavaSymbolProviders struct {
	Providers *firjava.LibraryProviders
	Storage   *firjava.EnhancedSymbolsStorage
	// Source is the source session's Java provider (queries go to it) with Java sources.
	Source *firjava.SourceSymbolProvider
}

// NewJavaSourceSymbolProviders are NewJavaSymbolProviders with Java sources: their provider
// over the library session.
func NewJavaSourceSymbolProviders(roots, sources []string) *JavaSymbolProviders {
	p := NewJavaSymbolProviders(roots)
	files := make([]java.SourceFile, len(sources))
	for i, s := range sources {
		files[i] = java.SourceFile{Path: s}
	}
	lib := providers.Composite{p.Providers.Library, p.Providers.Builtins, p.Providers.OptionalAnnotations}
	p.Source = firjava.NewJavaSourceProvider(1, p.Providers.Library.Classpath(), files, nil, lib, firjava.NewLanguageSettings(ts.LatestStable), nil)
	p.Storage = firjava.NewEnhancedSymbolsStorage(p.Source.Facade.Session())
	return p
}

func (p *JavaSymbolProviders) classLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	if p.Source != nil {
		return p.Source.ClassLike(id)
	}
	return p.Providers.Session.ClassSymbol(id)
}

func NewJavaSymbolProviders(roots []string) *JavaSymbolProviders {
	cp := classpath.New(roots, classpath.DefaultOptions())
	p := firjava.NewLibraryProviders(cp, nil, library.RustOracleOptions(), firjava.NewLanguageSettings(ts.LatestStable))
	return &JavaSymbolProviders{Providers: p, Storage: firjava.NewEnhancedSymbolsStorage(p.Session)}
}

func sortedCallableNames(m map[sema.Name][]sema.CallableSymbol) []sema.Name {
	names := make([]sema.Name, 0, len(m))
	for n := range m {
		names = append(names, n)
	}
	slices.SortFunc(names, func(a, b sema.Name) int { return strings.Compare(a.String(), b.String()) })
	return names
}

// JavaSymbolDump is the Go form of `ktrs-oracle java-symbols`.
func JavaSymbolDump(p *JavaSymbolProviders, queries []string) string {
	var b strings.Builder
	for _, q := range queries {
		id, ok := strings.CutPrefix(q, "class ")
		if !ok {
			b.WriteString("== bad query " + q + "\n")
			continue
		}
		b.WriteString("== class " + id + "\n")
		c, ok := p.classLike(sema.ParseClassId(id))
		if !ok {
			b.WriteString("absent\n")
			continue
		}
		if firjava.JavaClassInfo(c) == nil {
			b.WriteString("kotlin\n")
			continue
		}
		firjava.EnsureMembers(c)
		b.WriteString(library.RenderClass(c))
		m, ok := c.Data().Members.Get()
		if !ok {
			continue
		}
		for _, n := range sortedCallableNames(m.StaticCallables) {
			for _, s := range m.StaticCallables[n] {
				b.WriteString("static " + library.RenderCallable(s))
			}
		}
		all := append([]sema.CallableSymbol(nil), m.Constructors...)
		for _, n := range sortedCallableNames(m.Callables) {
			all = append(all, m.Callables[n]...)
		}
		for _, n := range sortedCallableNames(m.StaticCallables) {
			all = append(all, m.StaticCallables[n]...)
		}
		for _, s := range all {
			if e := p.Storage.Enhanced(s, nil); e == s {
				b.WriteString("enhanced " + s.Name().String() + ": same\n")
			} else {
				b.WriteString("enhanced " + library.RenderCallable(e))
			}
		}
	}
	return b.String()
}

// JavaSymbolQueries are `class <id>` for every class file of the roots ($ read as nesting).
func JavaSymbolQueries(roots []string) ([]string, error) {
	var out []string
	seen := map[string]bool{}
	for _, r := range roots {
		root, err := classpath.OpenRoot(r, classpath.DefaultOptions())
		if err != nil {
			return nil, err
		}
		root.Files(func(p string) bool {
			if strings.HasSuffix(p, ".class") && !strings.HasSuffix(p, "module-info.class") && !strings.HasSuffix(p, "package-info.class") &&
				!strings.Contains(p, "META-INF/") {
				q := "class " + strings.ReplaceAll(strings.TrimSuffix(p, ".class"), "$", ".")
				if !seen[q] {
					seen[q] = true
					out = append(out, q)
				}
			}
			return true
		})
		if err := root.Close(); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// CompareJavaSymbols dumps the queries in Go and in the Rust oracle: the number of blocks and
// the mismatching blocks (Go, Rust) by header.
func CompareJavaSymbols(oracle, dir string, roots, sources, queries []string) (int, map[string][2]string, error) {
	var p *JavaSymbolProviders
	if len(sources) > 0 {
		p = NewJavaSourceSymbolProviders(roots, sources)
	} else {
		p = NewJavaSymbolProviders(roots)
	}
	goDump := JavaSymbolDump(p, queries)
	cp, err := writeLines(dir, "java-symbols-classpath.txt", roots)
	if err != nil {
		return 0, nil, err
	}
	qf, err := writeLines(dir, "java-symbols-queries.txt", queries)
	if err != nil {
		return 0, nil, err
	}
	args := []string{"java-symbols", cp, qf}
	if len(sources) > 0 {
		sf, err := writeLines(dir, "java-symbols-sources.txt", sources)
		if err != nil {
			return 0, nil, err
		}
		args = append(args, sf)
	}
	out, err := run(oracle, args...)
	if err != nil {
		return 0, nil, err
	}
	goBlocks, rust := splitLibraryDump(goDump), splitLibraryDump(string(out))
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
	return len(goBlocks), bad, nil
}
