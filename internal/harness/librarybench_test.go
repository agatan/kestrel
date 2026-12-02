package harness

import "testing"

// BenchmarkLibraryLoad loads every symbol of the library jars through fresh providers.
func BenchmarkLibraryLoad(b *testing.B) {
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		b.Skip("no Kotlin library jars")
	}
	queries, err := LibraryQueries(jars)
	if err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	for b.Loop() {
		libraryLoadAll(jars, queries)
	}
}
