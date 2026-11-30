package oracle

import (
	"os"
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
