package harness

import (
	"testing"
)

// BenchmarkInference runs 200 generated inference scripts (Kotlin 2.4 features), for
// profiling.
func BenchmarkInference(b *testing.B) {
	scripts := make([]string, 200)
	for i := range scripts {
		scripts[i] = GenerateInferenceScript(1_000_003+uint64(i), 5, 30, "2.4")
	}
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		for _, s := range scripts {
			if _, err := RunSemaScript(s); err != nil {
				b.Fatal(err)
			}
		}
	}
}
