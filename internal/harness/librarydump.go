package harness

import (
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/sema"
)

// LibraryProviders are the library symbol providers of a classpath in kotlinc's order: the
// class files, the built-ins, the optional annotation classes. They use the Rust oracle's
// options (R5), as `kestrel-oracle library` does.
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

// libraryLoadAll loads every queried symbol through fresh providers: the number found.
func libraryLoadAll(roots, queries []string) int {
	p := NewLibraryProviders(roots)
	found := 0
	for _, q := range queries {
		found += libraryLoadOne(p, q)
	}
	return found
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

// KotlinLibraryJars are the Kotlin library jars of the differential tests:
// KESTREL_LIBRARY_JARS (colon-separated), else kotlin-stdlib 2.4.21 and the newest jar of some
// common Kotlin libraries in the Gradle cache (those present).
func KotlinLibraryJars() []string {
	if env := os.Getenv("KESTREL_LIBRARY_JARS"); env != "" {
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
