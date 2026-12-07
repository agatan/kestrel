package harness

import (
	"os"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/hir/rawbuilder"
	"github.com/agatan/kestrel/internal/sema"
)

// BenchmarkSemaScripts runs 200 generated type system scripts per iteration.
func BenchmarkSemaScripts(b *testing.B) {
	scripts := make([]string, 200)
	for i := range scripts {
		scripts[i] = GenerateSemaScript(1_000_003+uint64(i), 6, 40)
	}
	b.ReportAllocs()
	for b.Loop() {
		for _, s := range scripts {
			if _, err := RunSemaScript(s); err != nil {
				b.Fatal(err)
			}
		}
	}
}

// BenchmarkJavaSources builds every class of the Java sources listed in KESTREL_JAVA_BENCH_SOURCES
// (one path per line) over the JDK image, in a fresh session per iteration.
func BenchmarkJavaSources(b *testing.B) {
	list := os.Getenv("KESTREL_JAVA_BENCH_SOURCES")
	if list == "" {
		b.Skip("KESTREL_JAVA_BENCH_SOURCES not set")
	}
	data, err := os.ReadFile(list)
	if err != nil {
		b.Fatal(err)
	}
	sources := strings.Fields(string(data))
	var modules []string
	for _, r := range jvmRoots(b) {
		if strings.HasSuffix(r, "modules") {
			modules = append(modules, r)
		}
	}
	ids, err := JavaSourceClassIds(sources)
	if err != nil {
		b.Fatal(err)
	}
	_, ids = JavaDumpAll(JavaSession(modules, sources), ids)
	cids := make([]sema.ClassId, len(ids))
	for i, id := range ids {
		cids[i] = sema.ParseClassId(id)
	}
	b.ReportAllocs()
	for b.Loop() {
		if found, failed := javaBuildAll(modules, sources, cids); failed > 0 || found == 0 {
			b.Fatalf("found %d, failed %d", found, failed)
		}
	}
}

// BenchmarkRawHIR builds the raw HIR of every pre-parsed corpus file per iteration.
func BenchmarkRawHIR(b *testing.B) {
	repo, err := RepoRoot()
	if err != nil {
		b.Fatal(err)
	}
	c, err := Collect(DefaultRoots(repo)...)
	if err != nil {
		b.Fatal(err)
	}
	trees, _, _, err := ParsedCorpus(c.Files, true)
	if err != nil {
		b.Fatal(err)
	}
	b.ReportAllocs()
	for b.Loop() {
		for _, t := range trees {
			rawbuilder.BuildFile(t, sema.FileIdOf(0))
		}
	}
}
