package oracle

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/resolve/library"
	"github.com/agatan/ktrs/go/internal/sema"
)

// LibraryProviders are the library symbol providers of a classpath in kotlinc's order: the
// class files, the built-ins, the optional annotation classes. They use the Rust oracle's
// options (R5), as `ktrs-oracle library` does.
type LibraryProviders struct {
	Library  *library.JvmLibraryProvider
	Builtins *library.BuiltinsProvider
	Optional *library.OptionalAnnotationClassesProvider
}

func NewLibraryProviders(roots []string) *LibraryProviders {
	cp := classpath.New(roots, classpath.DefaultOptions())
	o := library.RustOracleOptions()
	lib := library.NewJvmLibraryProvider(cp, o, nil)
	return &LibraryProviders{Library: lib, Builtins: library.NewBuiltinsProvider(cp, nil, o), Optional: library.NewOptionalAnnotationClassesProvider(lib)}
}

func (p *LibraryProviders) classLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	if s, ok := p.Library.ClassLike(id); ok {
		return s, true
	}
	if s, ok := p.Builtins.ClassLike(id); ok {
		return s, true
	}
	return p.Optional.ClassLike(id)
}

func (p *LibraryProviders) callables(pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	out := p.Library.TopLevelCallables(nil, pkg, name)
	out = p.Builtins.TopLevelCallables(out, pkg, name)
	return p.Optional.TopLevelCallables(out, pkg, name)
}

// LibraryQueries lists what the library dump asks for: every class file of the roots as a
// class id (`$` read as nesting), the classes and functions of the built-ins, and every
// package of the .kotlin_module files.
func LibraryQueries(roots []string) ([]string, error) {
	var out []string
	seen := map[string]bool{}
	add := func(q string) {
		if !seen[q] {
			seen[q] = true
			out = append(out, q)
		}
	}
	var packages []string
	for _, r := range roots {
		root, err := classpath.OpenRoot(r, classpath.DefaultOptions())
		if err != nil {
			return nil, err
		}
		root.Files(func(p string) bool {
			if strings.HasSuffix(p, ".class") && !strings.HasSuffix(p, "module-info.class") && !strings.Contains(p, "META-INF/") {
				add("class " + strings.ReplaceAll(strings.TrimSuffix(p, ".class"), "$", "."))
			}
			return true
		})
		if err := root.Close(); err != nil {
			return nil, err
		}
	}
	p := NewLibraryProviders(roots)
	classes, functions := p.Builtins.Declarations()
	for _, c := range classes {
		add("class " + c.String())
	}
	for pkg, names := range functions {
		for _, n := range names {
			add("callables " + pkg.String() + " " + n.String())
		}
	}
	for _, pkg := range p.Library.ModulePackages() {
		packages = append(packages, pkg.String())
	}
	slices.Sort(packages)
	for _, pkg := range packages {
		add("package " + pkg)
	}
	return out, nil
}

// LibraryDump is the Go form of `ktrs-oracle library`.
func LibraryDump(p *LibraryProviders, queries []string) string {
	var b strings.Builder
	callables := func(pkg sema.FqName, fq, name string) {
		b.WriteString("== callables " + fq + " " + name + "\n")
		for _, c := range p.callables(pkg, sema.NewName(name)) {
			b.WriteString(library.RenderCallable(c))
			b.WriteString(library.DumpCallableExtras(c))
		}
	}
	for _, q := range queries {
		parts := strings.Split(q, " ")
		switch {
		case len(parts) == 2 && parts[0] == "class":
			b.WriteString("== class " + parts[1] + "\n")
			if c, ok := p.classLike(sema.ParseClassId(parts[1])); ok {
				b.WriteString(library.RenderClass(c))
				b.WriteString(library.DumpExtras(c))
			} else {
				b.WriteString("absent\n")
			}
		case len(parts) == 2 && parts[0] == "package":
			pkg := sema.ParseFqName(parts[1])
			var names []string
			for _, n := range p.Library.TopLevelCallableNames(pkg) {
				names = append(names, n.String())
			}
			slices.Sort(names)
			b.WriteString("== package " + parts[1] + "\n")
			for _, n := range names {
				b.WriteString(n + "\n")
			}
			for _, n := range names {
				callables(pkg, parts[1], n)
			}
		case len(parts) == 3 && parts[0] == "callables":
			callables(sema.ParseFqName(parts[1]), parts[1], parts[2])
		default:
			b.WriteString("== bad query " + q + "\n")
		}
	}
	return b.String()
}

// splitLibraryDump splits a dump into blocks by their header line (`== ...`).
func splitLibraryDump(out string) map[string]string {
	blocks := map[string]string{}
	head, start := "", -1
	flush := func(end int) {
		if start >= 0 {
			blocks[head] = out[start:end]
		}
	}
	for i := 0; i < len(out); {
		end := strings.IndexByte(out[i:], '\n')
		if end < 0 {
			end = len(out) - i - 1
		}
		line := out[i : i+end]
		if strings.HasPrefix(line, "== ") {
			flush(i)
			head, start = line[3:], i
		}
		i += end + 1
	}
	flush(len(out))
	return blocks
}

// CompareLibrary dumps the queries in Go and in the Rust oracle over the same classpath: the
// number of blocks compared and the mismatching blocks (Go, Rust) by header.
func CompareLibrary(oracle, dir string, roots, queries []string) (int, map[string][2]string, error) {
	goDump := LibraryDump(NewLibraryProviders(roots), queries)
	cp, err := writeLines(dir, "library-classpath.txt", roots)
	if err != nil {
		return 0, nil, err
	}
	qf, err := writeLines(dir, "library-queries.txt", queries)
	if err != nil {
		return 0, nil, err
	}
	out, err := run(oracle, "library", cp, qf)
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

// LibraryBenchResult is one timing of `bench library`: every pass loads the queried symbols
// through fresh providers over a fresh classpath (new roots, so the process-wide caches miss).
type LibraryBenchResult struct {
	Queries, Found, Iterations  int
	NsPerIter                   int64
	BytesPerIter, AllocsPerIter uint64
	ColdNs                      int64
}

// RustLibraryBench runs `ktrs-oracle bench library|library-par <iters> <classpath> <queries>`.
func RustLibraryBench(oracle, dir string, roots, queries []string, iters int, parallel bool) (LibraryBenchResult, error) {
	cp, err := writeLines(dir, "bench-library-classpath.txt", roots)
	if err != nil {
		return LibraryBenchResult{}, err
	}
	qf, err := writeLines(dir, "bench-library-queries.txt", queries)
	if err != nil {
		return LibraryBenchResult{}, err
	}
	what := "library"
	if parallel {
		what = "library-par"
	}
	out, err := run(oracle, "bench", what, strconv.Itoa(iters), cp, qf)
	if err != nil {
		return LibraryBenchResult{}, err
	}
	var r LibraryBenchResult
	if _, err := fmt.Sscan(string(out), &r.Queries, &r.Found, &r.Iterations, &r.NsPerIter, &r.BytesPerIter, &r.AllocsPerIter, &r.ColdNs); err != nil {
		return r, fmt.Errorf("ktrs-oracle bench library output %q: %w", out, err)
	}
	return r, nil
}

// libraryLoadAll loads every queried symbol through fresh providers: the number found.
func libraryLoadAll(roots, queries []string) int {
	p := NewLibraryProviders(roots)
	found := 0
	for _, q := range queries {
		found += libraryLoadOne(p, q)
	}
	return found
}

// libraryLoadAllParallel is libraryLoadAll with the queries spread over GOMAXPROCS workers
// sharing the providers.
func libraryLoadAllParallel(roots, queries []string) int {
	p := NewLibraryProviders(roots)
	var next, found atomic.Int64
	var wg sync.WaitGroup
	for range runtime.GOMAXPROCS(0) {
		wg.Go(func() {
			for {
				i := int(next.Add(1) - 1)
				if i >= len(queries) {
					return
				}
				found.Add(int64(libraryLoadOne(p, queries[i])))
			}
		})
	}
	wg.Wait()
	return int(found.Load())
}

func libraryLoadOne(p *LibraryProviders, q string) int {
	parts := strings.Split(q, " ")
	switch {
	case len(parts) == 2 && parts[0] == "class":
		if _, ok := p.classLike(sema.ParseClassId(parts[1])); ok {
			return 1
		}
	case len(parts) == 2 && parts[0] == "package":
		pkg := sema.ParseFqName(parts[1])
		n := 0
		for _, name := range p.Library.TopLevelCallableNames(pkg) {
			n += len(p.callables(pkg, name))
		}
		return n
	case len(parts) == 3 && parts[0] == "callables":
		return len(p.callables(sema.ParseFqName(parts[1]), sema.NewName(parts[2])))
	}
	return 0
}

// GoLibraryBench mirrors `ktrs-oracle bench library` (parallel: `bench library-par`).
func GoLibraryBench(roots, queries []string, iters int, parallel bool) LibraryBenchResult {
	load := libraryLoadAll
	if parallel {
		load = libraryLoadAllParallel
	}
	r := LibraryBenchResult{Queries: len(queries), Iterations: iters}
	cold := time.Now()
	r.Found = load(roots, queries)
	r.ColdNs = time.Since(cold).Nanoseconds()
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		load(roots, queries)
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r
}

// KotlinLibraryJars are the Kotlin library jars of the differential tests:
// KTRS_LIBRARY_JARS (colon-separated), else kotlin-stdlib 2.4.21 and the newest jar of some
// common Kotlin libraries in the Gradle cache (those present).
func KotlinLibraryJars() []string {
	if env := os.Getenv("KTRS_LIBRARY_JARS"); env != "" {
		return strings.Split(env, ":")
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return nil
	}
	cache := filepath.Join(home, ".gradle/caches/modules-2/files-2.1")
	var jars []string
	for _, a := range [][2]string{
		{"org.jetbrains.kotlin", "kotlin-stdlib"}, {"org.jetbrains.kotlinx", "kotlinx-coroutines-core-jvm"},
		{"org.jetbrains.kotlinx", "kotlinx-serialization-core-jvm"}, {"org.jetbrains.kotlinx", "kotlinx-serialization-json-jvm"},
		{"org.jetbrains.kotlinx", "kotlinx-datetime-jvm"}, {"org.jetbrains.kotlinx", "kotlinx-io-core-jvm"},
		{"com.squareup.okio", "okio-jvm"}, {"io.arrow-kt", "arrow-core-jvm"}, {"io.ktor", "ktor-utils-jvm"},
		{"io.ktor", "ktor-http-jvm"}, {"io.insert-koin", "koin-core-jvm"}, {"com.michael-bull.kotlin-result", "kotlin-result-jvm"},
		{"org.jetbrains.kotlin", "kotlin-reflect"},
	} {
		version := "*"
		if a[1] == "kotlin-stdlib" || a[1] == "kotlin-reflect" {
			version = "2.4.21"
		}
		found, _ := filepath.Glob(filepath.Join(cache, a[0], a[1], version, "*", a[1]+"-*.jar"))
		found = slices.DeleteFunc(found, func(p string) bool {
			return strings.HasSuffix(p, "-sources.jar") || strings.HasSuffix(p, "-javadoc.jar")
		})
		if len(found) == 0 {
			continue
		}
		// The newest version: Gradle cache paths sort by version directory well enough.
		slices.SortFunc(found, func(x, y string) int { return compareVersions(filepath.Base(x), filepath.Base(y)) })
		jars = append(jars, found[len(found)-1])
	}
	return jars
}

// compareVersions orders jar names by their dotted numeric version parts.
func compareVersions(a, b string) int {
	pa, pb := strings.FieldsFunc(a, notDigit), strings.FieldsFunc(b, notDigit)
	for i := 0; i < len(pa) && i < len(pb); i++ {
		x, _ := strconv.Atoi(pa[i])
		y, _ := strconv.Atoi(pb[i])
		if x != y {
			return x - y
		}
	}
	return len(pa) - len(pb)
}

func notDigit(r rune) bool { return r < '0' || r > '9' }
