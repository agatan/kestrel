package oracle

import (
	"os"
	"strconv"
	"strings"
	"testing"
)

// TestBodiesFile compares the body resolution dump of KTRS_BODIES_FILES (colon-separated) with
// the Rust oracle.
func TestBodiesFile(t *testing.T) {
	files := os.Getenv("KTRS_BODIES_FILES")
	if files == "" {
		t.Skip("KTRS_BODIES_FILES not set")
	}
	compareBodies(t, strings.Split(files, ":"))
}

// sampleBodies keeps every KTRS_BODIES_STEP-th file (default step; all with KTRS_BODIES_FULL=1).
func sampleBodies(files []string, step int) []string {
	if os.Getenv("KTRS_BODIES_FULL") == "1" {
		return files
	}
	if s, err := strconv.Atoi(os.Getenv("KTRS_BODIES_STEP")); err == nil && s > 0 {
		step = s
	}
	var sampled []string
	for i := 0; i < len(files); i += step {
		sampled = append(sampled, files[i])
	}
	return sampled
}

// The body resolution (types, callees, local declaration types, implicit types and body
// diagnostics) of the diagnostics test data matches the Rust ktrs_resolve.
func TestBodiesMatchRust(t *testing.T) {
	files, err := strippedCopies(t.TempDir(), headerTestFiles(t))
	if err != nil {
		t.Fatal(err)
	}
	compareBodies(t, sampleBodies(files, 10))
}

// The same on the everyday corpus.
func TestBodiesCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	compareBodies(t, sampleBodies(c.Files, 25))
}

// openBodyDiffs are the known differences from the Rust port not resolved yet (listed in
// docs/GO_REWRITE.md, Phase 7 part 3b), by path suffix.
var openBodyDiffs = map[string]string{
	"psi/DynamicSoftKeyword.kt": "the delegating constructor call of a class with a `dynamic` supertype: Rust INVISIBLE_REFERENCE of Nothing's constructor, Go UNRESOLVED_REFERENCE",
	"annotationsForResolve/lowPriorityTopLevelValAndObject.kt": "`baz.qux` with low-priority properties `baz` and an object `baz`: Rust resolves the object, Go the member property",
}

// deviationBodyDiffs are differences from the Rust port where Go follows kotlinc (R18 of
// docs/GO_REWRITE.md: annotation arguments are completed before their graph ends, so lambdas of
// their nested calls are analyzed), by path suffix. These files keep their diagnostics markup in
// the corpus, which turns the code inside the lambdas into other code.
var deviationBodyDiffs = map[string]string{
	"annotations/typeUse/kt45905.kt": "R18: the lambda of the (Java-as-Kotlin) @Target argument is analyzed",
	"exceptions/annotationWithWrongArgInDanglingModifierList.kt": "R18: the body of an anonymous function in an annotation argument is resolved",
}

func compareBodies(t *testing.T, files []string) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)
	n, bad, panics, times, err := CompareBodies(oracle, t.TempDir(), cp[:1:1], files)
	if err != nil {
		t.Fatal(err)
	}
	_ = cp
	// A Go panic is an identical block when the Rust port panics too (two inputs of the test data,
	// left open); otherwise the block differs and fails below.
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
		for suffix, why := range openBodyDiffs {
			if strings.HasSuffix(k, suffix) {
				t.Logf("open difference %s: %s", suffix, why)
				delete(bad, k)
			}
		}
	}
	t.Logf("%d/%d blocks identical (%d files, %d Go panics); go %v, rust %v", n-len(bad), n, len(files), len(panics), times[0], times[1])
	reportBlocks(t, bad, "KTRS_BODIES_DIFF")
}

// TestBodiesBench times body resolution (STATUS, IMPLICIT_TYPES, BODY_RESOLVE) of
// KTRS_BODIES_BENCH (a file with one Kotlin path per line, resolved as one module) in Go and in
// the Rust oracle, sequential and parallel.
func TestBodiesBench(t *testing.T) {
	list := os.Getenv("KTRS_BODIES_BENCH")
	if list == "" {
		t.Skip("KTRS_BODIES_BENCH not set")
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
		exprs, goTime, failures, err := BodiesBench(cp, files, iters, mode == "par")
		if err != nil {
			t.Fatal(err)
		}
		for _, f := range failures {
			t.Errorf("go failure: %v", f.Value)
		}
		out, err := run(oracle, "bench", "bodies", strconv.Itoa(iters), cpFile, list, mode)
		if err != nil {
			t.Fatal(err)
		}
		t.Logf("%s: %d files, %d expressions: go %v/iter; rust: %s", mode, len(files), exprs, goTime, strings.TrimSpace(string(out)))
	}
}
