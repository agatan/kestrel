package oracle

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

// The Java class symbols (headers with enhanced bounds and supertypes, declared members, every
// member enhanced) of java.base of the JDK image and of Java jars render like the Rust
// ktrs_resolve::java facade. KTRS_JAVA_SYMBOL_ROOTS (colon-separated) replaces the roots;
// KTRS_JAVA_SYMBOL_FILTER keeps the queries containing it.
func TestJavaSymbolsMatchRust(t *testing.T) {
	bin := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	roots := javaSymbolRoots(t)
	queries, err := JavaSymbolQueries(roots)
	if err != nil {
		t.Fatal(err)
	}
	if f := os.Getenv("KTRS_JAVA_SYMBOL_FILTER"); f != "" {
		queries = slices.DeleteFunc(queries, func(q string) bool { return !strings.Contains(q, f) })
	}
	n, bad, err := CompareJavaSymbols(bin, t.TempDir(), roots, nil, queries)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("%d/%d blocks identical (%d queries)", n-len(bad), n, len(queries))
	// Differences where Go follows kotlinc (docs/GO_REWRITE.md).
	applyPinnedDiffs(t, loadPinnedDiffs(t, "pinned_java_symbol_diffs.txt"), queries, bad)
	reportBlocks(t, bad, "KTRS_JAVA_SYMBOL_DIFF")
}

func javaSymbolRoots(t *testing.T) []string {
	if env := os.Getenv("KTRS_JAVA_SYMBOL_ROOTS"); env != "" {
		return strings.Split(env, ":")
	}
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
	}
	roots := []string{jars[0]}
	home, _ := os.UserHomeDir()
	cache := filepath.Join(home, ".gradle/caches/modules-2/files-2.1")
	for _, a := range [][2]string{{"com.google.guava", "guava"}, {"org.jetbrains", "annotations"}, {"org.jspecify", "jspecify"},
		{"com.fasterxml.jackson.core", "jackson-databind"}, {"com.squareup.okhttp3", "okhttp"}} {
		found, _ := filepath.Glob(filepath.Join(cache, a[0], a[1], "*", "*", a[1]+"-*.jar"))
		found = slices.DeleteFunc(found, func(p string) bool {
			return strings.HasSuffix(p, "-sources.jar") || strings.HasSuffix(p, "-javadoc.jar")
		})
		if len(found) > 0 {
			slices.SortFunc(found, func(x, y string) int { return compareVersions(filepath.Base(x), filepath.Base(y)) })
			roots = append(roots, found[len(found)-1])
		}
	}
	return roots
}

func reportBlocks(t *testing.T, bad map[string][2]string, env string) {
	t.Helper()
	keys := make([]string, 0, len(bad))
	for k := range bad {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	if out := os.Getenv(env); out != "" && len(keys) > 0 {
		var all []byte
		for _, k := range keys {
			all = append(all, "##### "+k+"\n--- go\n"+bad[k][0]+"--- rust\n"+bad[k][1]...)
		}
		if err := os.WriteFile(out, all, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	for i, k := range keys {
		if i == 5 {
			break
		}
		t.Errorf("%s\n--- go\n%s--- rust\n%s", k, bad[k][0], bad[k][1])
	}
	if len(keys) > 0 {
		t.Fatalf("%d blocks differ", len(keys))
	}
}

// The Java source facade over the repository's Java files and, with KTRS_JAVA_SOURCE_ROOTS
// (e.g. an extracted JDK src.zip's module directories), one session per root.
func TestJavaSourceSymbolsMatchRust(t *testing.T) {
	bin := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	var roots []string
	for _, r := range jvmRoots(t) {
		if strings.HasSuffix(r, "modules") {
			roots = append(roots, r)
		}
	}
	if jars := KotlinLibraryJars(); len(jars) > 0 {
		roots = append(roots, jars[0])
	}
	for i, sources := range javaSourceSets(t) {
		if len(sources) == 0 {
			continue
		}
		ids, err := JavaSourceClassIds(sources)
		if err != nil {
			t.Fatal(err)
		}
		_, ids = JavaDumpAll(JavaSession(roots, sources), ids)
		queries := make([]string, len(ids))
		for k, id := range ids {
			queries[k] = "class " + id
		}
		n, bad, err := CompareJavaSymbols(bin, t.TempDir(), roots, sources, queries)
		if err != nil {
			t.Fatal(err)
		}
		t.Logf("set %d: %d source files, %d/%d blocks identical", i, len(sources), n-len(bad), n)
		reportBlocks(t, bad, "KTRS_JAVA_SYMBOL_DIFF")
	}
}
