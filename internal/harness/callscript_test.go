package harness

import (
	"os"
	"regexp"
	"strings"
	"testing"
)

func callClasspath(t testing.TB) []string {
	t.Helper()
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
	}
	jdk := os.Getenv("KESTREL_JDK_IMAGE")
	if jdk == "" {
		jdk = "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home/lib/modules"
	}
	if _, err := os.Stat(jdk); err != nil {
		t.Skipf("no JDK image: %v", err)
	}
	return append(jars, jdk)
}

var callIds = regexp.MustCompile(`(TypeVariable|TypeParamId|Stub)\(\d+\)`)

// BenchmarkCalls resolves the expressions of generated call scripts (kestrel-oracle bench calls
// measures the same scripts in Rust).
func BenchmarkCalls(b *testing.B) {
	cp := callClasspath(b)
	var scripts []*CallScript
	n := 0
	for _, seed := range []uint64{1000003, 1000004, 1000005} {
		cs, err := PrepareCallScript(GenerateCallScript(seed, 200, 4, "2.3"), cp)
		if err != nil {
			b.Fatal(err)
		}
		cs = cs.Benchmarkable()
		n += cs.Len()
		scripts = append(scripts, cs)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for b.Loop() {
		for _, cs := range scripts {
			cs.ResolveAll()
		}
	}
	b.ReportMetric(float64(n), "exprs")
}

// The call script of the Rust calls unit tests (testdata/calls/basic.calls) resolves as
// kotlinc does (basic.out, produced by the Rust driver; type variable ids normalized).
func TestCallScriptExpectations(t *testing.T) {
	cp := callClasspath(t)
	script, err := os.ReadFile("testdata/calls/basic.calls")
	if err != nil {
		t.Fatal(err)
	}
	want, err := os.ReadFile("testdata/calls/basic.out")
	if err != nil {
		t.Fatal(err)
	}
	got, err := RunCallScript(string(script), cp)
	if err != nil {
		t.Fatal(err)
	}
	if g := callIds.ReplaceAllString(got, "$1(_)"); g != string(want) {
		gl, wl := strings.Split(g, "\n"), strings.Split(string(want), "\n")
		for i := 0; i < max(len(gl), len(wl)); i++ {
			var a, b string
			if i < len(wl) {
				a = wl[i]
			}
			if i < len(gl) {
				b = gl[i]
			}
			if a != b {
				t.Errorf("line %d\nwant: %s\ngot:  %s", i, a, b)
			}
		}
	}
}
