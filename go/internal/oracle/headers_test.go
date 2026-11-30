package oracle

import (
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// headerTestFiles are the diagnostics test data of the Kotlin checkout (KOTLIN_REPO, default
// third_party/kotlin): base tests (or their .fir.kt variants), every step-th unless
// KTRS_HEADER_FULL=1 (KTRS_HEADER_STEP, default 25); KTRS_HEADER_FILTER keeps the paths
// containing it.
func headerTestFiles(t *testing.T) []string {
	repo := os.Getenv("KOTLIN_REPO")
	if repo == "" {
		repo = "../../../third_party/kotlin"
	}
	root := filepath.Join(repo, "compiler/testData/diagnostics")
	var files []string
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		name := d.Name()
		if d.IsDir() || !strings.HasSuffix(name, ".kt") {
			return nil
		}
		stem := strings.TrimSuffix(name, ".kt")
		if strings.Contains(stem, ".") {
			return nil
		}
		fir := filepath.Join(filepath.Dir(p), stem+".fir.kt")
		if _, err := os.Stat(fir); err == nil {
			p = fir
		}
		files = append(files, p)
		return nil
	})
	if err != nil {
		t.Skipf("no diagnostics test data: %v", err)
	}
	slices.Sort(files)
	if f := os.Getenv("KTRS_HEADER_FILTER"); f != "" {
		files = slices.DeleteFunc(files, func(p string) bool { return !strings.Contains(p, f) })
	}
	if os.Getenv("KTRS_HEADER_FULL") != "1" {
		step := 25
		if s, err := strconv.Atoi(os.Getenv("KTRS_HEADER_STEP")); err == nil && s > 0 {
			step = s
		}
		var sampled []string
		for i := 0; i < len(files); i += step {
			sampled = append(sampled, files[i])
		}
		files = sampled
	}
	return files
}

// The header-phase diagnostics (IMPORTS, SUPERTYPES, SEALED_CLASS_INHERITORS, TYPES,
// annotations, import checks) of the diagnostics test data, each file a single-file module over
// kotlin-stdlib and the JDK image, match the Rust ktrs_resolve.
func TestHeaderDiagnosticsMatchRust(t *testing.T) {
	compareHeaders(t, headerTestFiles(t))
}

// The same on the everyday corpus (every KTRS_HEADER_STEP-th file, all with KTRS_HEADER_FULL=1).
func TestHeaderDiagnosticsCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	files := c.Files
	if os.Getenv("KTRS_HEADER_FULL") != "1" {
		step := 25
		if s, err := strconv.Atoi(os.Getenv("KTRS_HEADER_STEP")); err == nil && s > 0 {
			step = s
		}
		var sampled []string
		for i := 0; i < len(files); i += step {
			sampled = append(sampled, files[i])
		}
		files = sampled
	}
	compareHeaders(t, files)
}

// The statuses after STATUS of the diagnostics test data and of the corpus match the Rust
// ktrs_resolve (StatusPhase).
func TestStatusesMatchRust(t *testing.T) {
	files, err := strippedCopies(t.TempDir(), headerTestFiles(t))
	if err != nil {
		t.Fatal(err)
	}
	compareWith(t, files, CompareStatuses, "KTRS_STATUS_DIFF")
}

func TestStatusesCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	files := c.Files
	if os.Getenv("KTRS_HEADER_FULL") != "1" {
		var sampled []string
		for i := 0; i < len(files); i += 25 {
			sampled = append(sampled, files[i])
		}
		files = sampled
	}
	compareWith(t, files, CompareStatuses, "KTRS_STATUS_DIFF")
}

// The diagnostics of the ported header checkers (no resolved bodies) of the diagnostics test
// data and of the corpus match the Rust ktrs_resolve checkers.
func TestHeaderCheckersMatchRust(t *testing.T) {
	files, err := strippedCopies(t.TempDir(), headerTestFiles(t))
	if err != nil {
		t.Fatal(err)
	}
	compareWith(t, files, CompareHeaderCheckers, "KTRS_CHECKER_DIFF")
	t.Logf("%d files skipped: the Rust header-only checkers panicked", RustCheckerPanics)
}

func TestHeaderCheckersCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	files := c.Files
	if os.Getenv("KTRS_HEADER_FULL") != "1" {
		var sampled []string
		for i := 0; i < len(files); i += 25 {
			sampled = append(sampled, files[i])
		}
		files = sampled
	}
	compareWith(t, files, CompareHeaderCheckers, "KTRS_CHECKER_DIFF")
	t.Logf("%d files skipped: the Rust header-only checkers panicked", RustCheckerPanics)
}

func compareHeaders(t *testing.T, files []string) {
	compareWith(t, files, CompareHeaderDiagnostics, "KTRS_HEADER_DIFF")
}

func compareWith(t *testing.T, files []string, compare func(oracle, dir string, classpath, files []string) (int, map[string][2]string, []*HeaderPanic, error), diffEnv string) {
	bin := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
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
	n, bad, panics, err := compare(bin, t.TempDir(), []string{jars[0], jdk}, files)
	if err != nil {
		t.Fatal(err)
	}
	for i, p := range panics {
		if i == 5 {
			break
		}
		t.Logf("%v", p)
	}
	// The pinned kotlinc-following deviations of the `checks` dump (header checkers report a part
	// of them; no stale-pin check, the header dumps do not show every pinned line).
	applyPinnedDiffs(t, loadPinnedDiffs(t, "pinned_check_diffs.txt"), nil, bad)
	t.Logf("%d/%d blocks identical (%d files, %d Go panics)", n-len(bad), n, len(files), len(panics))
	reportBlocks(t, bad, diffEnv)
}

// BenchmarkHeaderDiagnostics dumps the header diagnostics of every KTRS_HEADER_STEP-th test
// data file, for profiling.
func BenchmarkHeaderDiagnostics(b *testing.B) {
	t := &testing.T{}
	files := headerTestFiles(t)
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		b.Skip("no kotlin-stdlib jar")
	}
	cp := []string{jars[0], "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home/lib/modules"}
	texts := make([][]byte, len(files))
	for i, f := range files {
		t, err := os.ReadFile(f)
		if err != nil {
			b.Fatal(err)
		}
		texts[i] = t
	}
	b.ResetTimer()
	for range b.N {
		for i, f := range files {
			if _, err := headerDiagnosticsOfText(cp, f, texts[i]); err != nil {
				if _, ok := err.(*HeaderPanic); !ok {
					b.Fatal(err)
				}
			}
		}
	}
}

// BenchmarkStatuses dumps the statuses (header phases and STATUS) of every KTRS_HEADER_STEP-th
// test data file, for profiling.
func BenchmarkStatuses(b *testing.B) {
	t := &testing.T{}
	files := headerTestFiles(t)
	jars := KotlinLibraryJars()
	if len(jars) == 0 {
		b.Skip("no kotlin-stdlib jar")
	}
	cp := []string{jars[0], "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home/lib/modules"}
	texts := make([][]byte, len(files))
	for i, f := range files {
		t, err := os.ReadFile(f)
		if err != nil {
			b.Fatal(err)
		}
		texts[i] = t
	}
	b.ResetTimer()
	for range b.N {
		for i, f := range files {
			if _, err := statusesOfText(cp, f, texts[i]); err != nil {
				if _, ok := err.(*HeaderPanic); !ok {
					b.Fatal(err)
				}
			}
		}
	}
}
