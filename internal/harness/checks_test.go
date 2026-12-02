package harness

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
)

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
	err = filepath.WalkDir(filepath.Join(root, "testdata/everyday"), func(p string, d os.DirEntry, err error) error {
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
