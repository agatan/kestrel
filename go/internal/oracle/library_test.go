package oracle

import (
	"os"
	"path/filepath"
	"slices"
	"testing"
)

// The deserialized symbols of Kotlin libraries (every class file, the built-ins and every
// package's top-level callables of kotlin-stdlib and common Kotlin libraries) render like the
// Rust ktrs_resolve::library, with the side-table data, contracts and parameter annotations.
func TestLibraryMatchesRust(t *testing.T) {
	bin := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no Kotlin library jars (KTRS_LIBRARY_JARS)")
	}
	for _, jar := range jars {
		t.Log(filepath.Base(jar))
	}
	queries, err := LibraryQueries(jars)
	if err != nil {
		t.Fatal(err)
	}
	n, bad, err := CompareLibrary(bin, t.TempDir(), jars, queries)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("%d/%d blocks identical (%d queries)", n-len(bad), n, len(queries))
	keys := make([]string, 0, len(bad))
	for k := range bad {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	if out := os.Getenv("KTRS_LIBRARY_DIFF"); out != "" && len(keys) > 0 {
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
