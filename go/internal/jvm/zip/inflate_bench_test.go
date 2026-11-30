package zip

import (
	"os"
	"path/filepath"
	"testing"
)

func benchJar(b *testing.B) string {
	if p := os.Getenv("KTRS_BENCH_JAR"); p != "" {
		return p
	}
	home, err := os.UserHomeDir()
	if err != nil {
		b.Fatal(err)
	}
	jars, err := filepath.Glob(filepath.Join(home, ".gradle/wrapper/dists/*/*/*/lib/kotlin-stdlib-2.4.21.jar"))
	if err != nil {
		b.Fatal(err)
	}
	if len(jars) == 0 {
		b.Skip("no kotlin-stdlib-2.4.21.jar (set KTRS_BENCH_JAR)")
	}
	return jars[0]
}

func inflateAll(b *testing.B, a *Archive, buf []byte) ([]byte, int64) {
	var n int64
	for i := range a.entries {
		raw, e, err := a.compressed(uint32(i), "")
		if err != nil {
			b.Fatal(err)
		}
		if e.method != methodDeflated {
			continue
		}
		out, err := a.inflate(raw, e.uncompressedSize, "", buf)
		if err != nil {
			b.Fatal(err)
		}
		buf = out[:0]
		n += int64(len(out))
	}
	return buf, n
}

// BenchmarkInflateJar inflates every deflated entry of a jar kept open (mapped and paged in).
func BenchmarkInflateJar(b *testing.B) {
	a, err := Open(benchJar(b), DefaultRelease)
	if err != nil {
		b.Fatal(err)
	}
	defer a.Close()
	buf, n := inflateAll(b, a, nil)
	b.SetBytes(n)
	b.ReportAllocs()
	for b.Loop() {
		buf, _ = inflateAll(b, a, buf)
	}
}

// BenchmarkInflateJarReopen maps the jar again per iteration (page faults included).
func BenchmarkInflateJarReopen(b *testing.B) {
	path := benchJar(b)
	b.ReportAllocs()
	var buf []byte
	for b.Loop() {
		a, err := Open(path, DefaultRelease)
		if err != nil {
			b.Fatal(err)
		}
		var n int64
		buf, n = inflateAll(b, a, buf)
		b.SetBytes(n)
		if err := a.Close(); err != nil {
			b.Fatal(err)
		}
	}
}
