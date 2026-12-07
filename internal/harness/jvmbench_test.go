package harness

import "testing"

// BenchmarkJVMScan decodes every class file of the roots in KESTREL_JVM_ROOTS (or the default
// stdlib jar and JDK image, see jvmRoots) per iteration, on one goroutine.
func BenchmarkJVMScan(b *testing.B) {
	roots := jvmRoots(b)
	b.ReportAllocs()
	for b.Loop() {
		if _, err := GoJVMBench(roots, 1, false); err != nil {
			b.Fatal(err)
		}
	}
}
