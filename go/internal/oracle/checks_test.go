package oracle

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// The final diagnostics of the whole pipeline (header phases, bodies, checkers, @Suppress and
// severities) on KTRS_CHECKS_FILES (colon-separated), compared with Rust.
func TestChecksFile(t *testing.T) {
	files := os.Getenv("KTRS_CHECKS_FILES")
	if files == "" {
		t.Skip("KTRS_CHECKS_FILES not set")
	}
	compareChecks(t, strings.Split(files, ":"))
}

// The same on the diagnostics test data (sampled; KTRS_BODIES_FULL=1 for all).
func TestChecksMatchRust(t *testing.T) {
	files, err := strippedCopies(t.TempDir(), headerTestFiles(t))
	if err != nil {
		t.Fatal(err)
	}
	compareChecks(t, sampleBodies(files, 10))
}

// The same on the everyday corpus.
func TestChecksCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	compareChecks(t, sampleBodies(c.Files, 25))
}

func compareChecks(t *testing.T, files []string) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)
	n, bad, panics, times, err := CompareChecks(oracle, t.TempDir(), cp[:1:1], files)
	if err != nil {
		t.Fatal(err)
	}
	for i, p := range panics {
		if i == 5 {
			break
		}
		t.Logf("%v", p)
	}
	for k := range bad {
		for suffix, why := range deviationBodyDiffs {
			if strings.HasSuffix(k, suffix) {
				t.Logf("difference from Rust %s: %s", suffix, why)
				delete(bad, k)
			}
		}
	}
	applyPinnedDiffs(t, loadPinnedDiffs(t, "pinned_check_diffs.txt"), files, bad)
	t.Logf("%d/%d blocks identical (%d files, %d Go panics); go %v, rust %v", n-len(bad), n, len(files), len(panics), times[0], times[1])
	reportBlocks(t, bad, "KTRS_CHECKS_DIFF")
}

// TestChecksBench times the checker stage of KTRS_CHECKS_BENCH (a file with one Kotlin path per
// line, one module) in Go and in the Rust oracle (KTRS_BODIES_BENCH_ITERS iterations). Go runs
// the ported checkers, Rust all of them; the finish-only times compare the shared part.
func TestChecksBench(t *testing.T) {
	list := os.Getenv("KTRS_CHECKS_BENCH")
	if list == "" {
		t.Skip("KTRS_CHECKS_BENCH not set")
	}
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)[:1]
	text, err := os.ReadFile(list)
	if err != nil {
		t.Fatal(err)
	}
	files := strings.Fields(string(text))
	iters := 3
	if s, err := strconv.Atoi(os.Getenv("KTRS_BODIES_BENCH_ITERS")); err == nil && s > 0 {
		iters = s
	}
	check, finish, n, err := ChecksBench(cp, files, iters)
	if err != nil {
		t.Fatal(err)
	}
	cpFile, err := writeLines(t.TempDir(), "cp.txt", cp)
	if err != nil {
		t.Fatal(err)
	}
	out, err := run(oracle, "bench", "checks", strconv.Itoa(iters), cpFile, list)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("%d files: go check %v, finish %v (%d diagnostics); rust (files iters check-ns finish-ns diagnostics): %s", len(files), check, finish, n, strings.TrimSpace(string(out)))
}

// R23: the checkers visit the assignment wrapped by the error expression of an assignment used
// as an expression (FirErrorExpression.nonExpressionElement), as kotlinc does
// (assigningAssignments.kt: NO_SET_METHOD on both indexed assignments).
func TestChecksVisitAssignmentInExpressionContext(t *testing.T) {
	file := filepath.Join(t.TempDir(), "a.kt")
	src := `class M { operator fun get(k: String): String = k }
fun f(m: M) {
    val a = m["4"] = ""
    m["4"] = ""
}
`
	if err := os.WriteFile(file, []byte(src), 0o644); err != nil {
		t.Fatal(err)
	}
	out, err := ChecksOf(callClasspath(t)[:1], file)
	if err != nil {
		t.Fatal(err)
	}
	if n := strings.Count(out, " NO_SET_METHOD "); n != 2 {
		t.Errorf("NO_SET_METHOD reported %d times, want 2:\n%s", n, out)
	}
}

// TestPipelineBench times the analysis of `ktrs check` (header phases, bodies, checkers) on
// KTRS_CHECKS_BENCH in Go and in the Rust oracle, sequentially (one thread: GOMAXPROCS=1,
// RAYON_NUM_THREADS=1) and in parallel.
func TestPipelineBench(t *testing.T) {
	list := os.Getenv("KTRS_CHECKS_BENCH")
	if list == "" {
		t.Skip("KTRS_CHECKS_BENCH not set")
	}
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)[:1]
	text, err := os.ReadFile(list)
	if err != nil {
		t.Fatal(err)
	}
	files := strings.Fields(string(text))
	iters := 3
	if s, err := strconv.Atoi(os.Getenv("KTRS_BODIES_BENCH_ITERS")); err == nil && s > 0 {
		iters = s
	}
	cpFile, err := writeLines(t.TempDir(), "cp.txt", cp)
	if err != nil {
		t.Fatal(err)
	}
	for _, mode := range []string{"seq", "par"} {
		procs := runtime.GOMAXPROCS(0)
		if mode == "seq" {
			runtime.GOMAXPROCS(1)
		}
		d, n, err := PipelineBench(cp, files, iters, mode == "par")
		runtime.GOMAXPROCS(procs)
		if err != nil {
			t.Fatal(err)
		}
		cmd := exec.Command(oracle, "bench", "pipeline", strconv.Itoa(iters), cpFile, list, mode)
		cmd.Env = os.Environ()
		if mode == "seq" {
			cmd.Env = append(cmd.Env, "RAYON_NUM_THREADS=1")
		}
		out, err := cmd.Output()
		if err != nil {
			t.Fatal(err)
		}
		t.Logf("%s: %d files: go %v (%d diagnostics); rust (files iters ns diagnostics): %s", mode, len(files), d, n, strings.TrimSpace(string(out)))
	}
}

// checksOfSource is ChecksOf on a temporary file with the given text.
func checksOfSource(t *testing.T, src string) string {
	t.Helper()
	file := filepath.Join(t.TempDir(), "a.kt")
	if err := os.WriteFile(file, []byte(src), 0o644); err != nil {
		t.Fatal(err)
	}
	out, err := ChecksOf(callClasspath(t)[:1], file)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

// An annotation class named Suppress nested in a containing class shadows kotlin.Suppress: it
// suppresses nothing.
func TestNestedSuppressAnnotationIsNotKotlinSuppress(t *testing.T) {
	nested := checksOfSource(t, `class Outer {
    annotation class Suppress(vararg val names: String)
    @Suppress("UNNECESSARY_NOT_NULL_ASSERTION")
    fun f(a: String) = a!!
}
`)
	if !strings.Contains(nested, " UNNECESSARY_NOT_NULL_ASSERTION ") {
		t.Errorf("Outer.Suppress suppressed the warning:\n%s", nested)
	}
	real := checksOfSource(t, `class Outer {
    @Suppress("UNNECESSARY_NOT_NULL_ASSERTION")
    fun f(a: String) = a!!
}
`)
	if strings.Contains(real, " UNNECESSARY_NOT_NULL_ASSERTION ") {
		t.Errorf("kotlin.Suppress did not suppress the warning:\n%s", real)
	}
}

// A declaration wrapped by an error expression (forbidden labels) is checked like any other.
func TestChecksVisitDeclarationInErrorExpression(t *testing.T) {
	out := checksOfSource(t, `fun g() {
    a@ b@ fun local(x: String) = x!!
}
`)
	if !strings.Contains(out, " UNNECESSARY_NOT_NULL_ASSERTION ") {
		t.Errorf("the body of the labeled local function was not checked:\n%s", out)
	}
}

// The checker stage gives the same diagnostics on 1 and GOMAXPROCS goroutines (the concurrency
// contract of checkers.CheckFiles), with parallel and sequential header phases and bodies. Run
// it with -race too.
func TestCheckFilesParallelMatchesSequential(t *testing.T) {
	root, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	var files []string
	err = filepath.WalkDir(filepath.Join(root, "crates/ktrs_resolve/tests/everyday"), func(p string, d os.DirEntry, err error) error {
		if err == nil && !d.IsDir() && strings.HasSuffix(p, ".kt") {
			files = append(files, p)
		}
		return err
	})
	if err != nil {
		t.Skipf("no everyday corpus: %v", err)
	}
	if testing.Short() {
		files = files[:min(len(files), 150)]
	}
	mf, err := readMemoryFiles(files)
	if err != nil {
		t.Fatal(err)
	}
	cp := callClasspath(t)[:1]
	render := func(parallel bool) []string {
		procs := runtime.GOMAXPROCS(0)
		if !parallel {
			runtime.GOMAXPROCS(1)
		}
		defer runtime.GOMAXPROCS(procs)
		p, err := buildModule(cp, mf)
		if err != nil {
			t.Fatal(err)
		}
		ds, err := analyzeModule(p, parallel)
		if err != nil {
			t.Fatal(err)
		}
		out := make([]string, len(ds))
		for i, d := range ds {
			out[i] = fmt.Sprintf("%s %v %s %v %v %q", files[d.File.Idx()], d.Source, d.Factory, d.Severity, d.Positioning, d.Args)
		}
		slices.Sort(out)
		return out
	}
	seq, par := render(false), render(true)
	if len(seq) == 0 {
		t.Fatal("no diagnostics: the analysis did not run")
	}
	if !slices.Equal(seq, par) {
		for i := 0; i < min(len(seq), len(par)); i++ {
			if seq[i] != par[i] {
				t.Fatalf("first difference at %d of %d/%d:\n seq %s\n par %s", i, len(seq), len(par), seq[i], par[i])
			}
		}
		t.Fatalf("sequential %d diagnostics, parallel %d", len(seq), len(par))
	}
	t.Logf("%d files, %d identical diagnostics", len(files), len(seq))
}
