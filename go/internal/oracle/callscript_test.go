package oracle

import (
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
)

func callClasspath(t testing.TB) []string {
	t.Helper()
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
	}
	jdk := os.Getenv("KTRS_JDK_IMAGE")
	if jdk == "" {
		jdk = "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home/lib/modules"
	}
	if _, err := os.Stat(jdk); err != nil {
		t.Skipf("no JDK image: %v", err)
	}
	return append(jars, jdk)
}

var callIds = regexp.MustCompile(`(TypeVariable|TypeParamId|Stub)\(\d+\)`)

// TestCallScriptFile runs KTRS_CALL_SCRIPT with the Go and the Rust drivers.
func TestCallScriptFile(t *testing.T) {
	path := os.Getenv("KTRS_CALL_SCRIPT")
	if path == "" {
		t.Skip("KTRS_CALL_SCRIPT not set")
	}
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)
	script, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	rust, err := run(oracle, append([]string{"calls", path}, cp...)...)
	if err != nil {
		t.Fatal(err)
	}
	goOut, err := RunCallScript(string(script), cp)
	if err != nil {
		t.Fatal(err)
	}
	r, g := callIds.ReplaceAllString(string(rust), "$1(_)"), callIds.ReplaceAllString(goOut, "$1(_)")
	if r != g {
		rl, gl := strings.Split(r, "\n"), strings.Split(g, "\n")
		for i := 0; i < max(len(rl), len(gl)); i++ {
			var a, b string
			if i < len(rl) {
				a = rl[i]
			}
			if i < len(gl) {
				b = gl[i]
			}
			if a != b {
				t.Errorf("line %d\nrust: %s\ngo:   %s", i, a, b)
			}
		}
	}
	t.Logf("go:\n%s", goOut)
}

// Generated call scripts resolve alike in Go and Rust (KTRS_CALL_SCRIPTS scripts of 200
// expressions per language version, seed KTRS_CALL_SEED).
func TestCallsMatchRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)
	n, seed := 3, uint64(1)
	if v := os.Getenv("KTRS_CALL_SCRIPTS"); v != "" {
		var err error
		if n, err = strconv.Atoi(v); err != nil {
			t.Fatal(err)
		}
	}
	if v := os.Getenv("KTRS_CALL_SEED"); v != "" {
		var err error
		if seed, err = strconv.ParseUint(v, 10, 64); err != nil {
			t.Fatal(err)
		}
	}
	dir := t.TempDir()
	exprs, lines, differ, rustPanics, goPanics := 0, 0, 0, 0, 0
	for li, language := range []string{"2.3", "2.4", "2.2"} {
		for i := range n {
			script := GenerateCallScript(seed*1_000_003+uint64(li*n+i), 200, 4, language)
			path := filepath.Join(dir, "s.calls")
			if err := os.WriteFile(path, []byte(script), 0o644); err != nil {
				t.Fatal(err)
			}
			rust, err := run(oracle, append([]string{"calls", path}, cp...)...)
			if err != nil {
				t.Fatal(err)
			}
			goOut, err := RunCallScript(script, cp)
			if err != nil {
				t.Fatal(err)
			}
			rb, gb := byExpression(string(rust)), byExpression(goOut)
			for k, r := range rb {
				exprs++
				g := gb[k]
				if strings.HasSuffix(r, " panic\n") {
					rustPanics++
					continue
				}
				if strings.HasSuffix(g, " panic\n") {
					goPanics++
				}
				lines += strings.Count(r, "\n")
				if callIds.ReplaceAllString(r, "$1(_)") != callIds.ReplaceAllString(g, "$1(_)") {
					differ++
					if differ <= 10 {
						t.Errorf("%s (seed %d) expression %s\n%s\nrust:\n%sgo:\n%s", language, seed*1_000_003+uint64(li*n+i), k, exprLine(script, k), r, g)
					}
				}
			}
		}
	}
	t.Logf("%d expressions (%d lines), %d differ, %d Rust panics skipped, %d Go-only panics", exprs, lines, differ, rustPanics, goPanics)
}

// byExpression groups the output lines of a call script by expression line number.
func byExpression(out string) map[string]string {
	m := map[string]string{}
	for _, l := range strings.SplitAfter(out, "\n") {
		if l == "" {
			continue
		}
		k, _, _ := strings.Cut(l, " ")
		k, _, _ = strings.Cut(k, ".")
		m[k] += l
	}
	return m
}

func exprLine(script, k string) string {
	_, exprs, _ := strings.Cut(script, "\n%%\n")
	i, _ := strconv.Atoi(k)
	ls := strings.Split(exprs, "\n")
	if i < len(ls) {
		return ls[i]
	}
	return ""
}

// BenchmarkCalls resolves the expressions of generated call scripts (ktrs-oracle bench calls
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
