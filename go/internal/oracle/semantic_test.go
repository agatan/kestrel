package oracle

import (
	"os"
	"slices"
	"strings"
	"testing"
	"time"
)

// CompareSemantic dumps the semantic model of files in Go and in the Rust oracle and returns
// the number of blocks and the mismatching ones (Go, Rust).
func CompareSemantic(t *testing.T, oracle string, classpath, files []string) (int, map[string][2]string) {
	t.Helper()
	dir := t.TempDir()
	var b strings.Builder
	t0 := time.Now()
	for _, f := range files {
		s, err := SemanticOf(classpath, f)
		if err != nil {
			if _, ok := err.(*BodyPanic); !ok {
				t.Fatal(err)
			}
			t.Logf("%v", err)
		}
		b.WriteString(s)
	}
	goTime := time.Since(t0)
	cp, err := writeLines(dir, "semantic-classpath.txt", classpath)
	if err != nil {
		t.Fatal(err)
	}
	fl, err := writeLines(dir, "semantic-files.txt", files)
	if err != nil {
		t.Fatal(err)
	}
	t1 := time.Now()
	out, err := run(oracle, "semantic", cp, fl)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("go %v, rust %v", goTime, time.Since(t1))
	goBlocks := splitLibraryDump(sortSymbolLines(normalizeBodies(b.String())))
	rust := splitLibraryDump(sortSymbolLines(normalizeBodies(normalizeRustHeaderDump(string(out)))))
	bad := map[string][2]string{}
	for k, g := range goBlocks {
		r := rust[k]
		if strings.HasSuffix(r, "\npanic\n") && !strings.HasSuffix(g, "\npanic\n") {
			continue
		}
		if r != g {
			bad[k] = [2]string{g, r}
		}
	}
	for k, r := range rust {
		if _, ok := goBlocks[k]; !ok {
			bad[k] = [2]string{"", r}
		}
	}
	return len(goBlocks), bad
}

// sortSymbolLines sorts the symbol table lines (`s ...`) of each block: the dumps sort them
// before the error type renderings are normalized.
func sortSymbolLines(dump string) string {
	lines := strings.SplitAfter(dump, "\n")
	for i := 0; i < len(lines); {
		if !strings.HasPrefix(lines[i], "s ") {
			i++
			continue
		}
		j := i
		for j < len(lines) && strings.HasPrefix(lines[j], "s ") {
			j++
		}
		slices.Sort(lines[i:j])
		i = j
	}
	return strings.Join(lines, "")
}

func withoutDiagnosticLines(block string) string {
	var b strings.Builder
	for _, l := range strings.SplitAfter(block, "\n") {
		if !strings.HasPrefix(l, "d ") {
			b.WriteString(l)
		}
	}
	return b.String()
}

func compareSemantic(t *testing.T, files []string) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)
	n, bad := CompareSemantic(t, oracle, cp[:1:1], files)
	// The compiler diagnostics of files with pinned `checks` deviations (Go follows kotlinc
	// there, docs/GO_REWRITE.md) differ as pinned; the rest of their blocks must be identical.
	for k, blocks := range bad {
		for _, p := range loadPinnedDiffs(t, "pinned_check_diffs.txt") {
			if strings.HasSuffix(k, p.suffix) && withoutDiagnosticLines(blocks[0]) == withoutDiagnosticLines(blocks[1]) {
				t.Logf("difference from Rust %s: %s (compiler diagnostics, pinned in pinned_check_diffs.txt)", k, p.deviation)
				delete(bad, k)
				break
			}
		}
	}
	// Differences of the model itself where Go follows kotlinc (docs/GO_REWRITE.md).
	applyPinnedDiffs(t, loadPinnedDiffs(t, "pinned_semantic_diffs.txt"), files, bad)
	t.Logf("%d/%d blocks identical after the pinned differences", n-len(bad), n)
	reportBlocks(t, bad, "KTRS_SEMANTIC_DIFF")
}

// The lint semantic model (every query of the backend on every node, the symbols met and the
// compiler diagnostics) on KTRS_SEMANTIC_FILES (colon-separated), compared with Rust.
func TestSemanticFile(t *testing.T) {
	files := os.Getenv("KTRS_SEMANTIC_FILES")
	if files == "" {
		t.Skip("KTRS_SEMANTIC_FILES not set")
	}
	compareSemantic(t, strings.Split(files, ":"))
}

// The same on the everyday corpus (sampled; KTRS_BODIES_FULL=1 for all).
func TestSemanticCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	compareSemantic(t, sampleBodies(c.Files, 50))
}
