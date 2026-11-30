package oracle

import "testing"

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
