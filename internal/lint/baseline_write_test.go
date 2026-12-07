package lint

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func issueAt(base, file, rule, signature string, line uint32) Issue {
	return Issue{Rule: rule, RuleSet: "custom", Path: filepath.Join(base, file), Line: line, Signature: signature}
}

// kestrel's format: written sorted with counts, read back it suppresses every finding it was
// written from, whatever their lines, and an entry is stale once fewer findings use it.
func TestNativeBaselineRoundTripAndStaleCounts(t *testing.T) {
	base := t.TempDir()
	issues := []Issue{
		issueAt(base, "src/b/B.kt", "NoPrintln", "B.kt$fun g()", 9),
		issueAt(base, "src/a/A.kt", "NoPrintln", "A.kt$fun f()", 3),
		issueAt(base, "src/a/A.kt", "NoPrintln", "A.kt$fun f()", 4),
		issueAt(base, "src/a/A.kt", "NoSleep", "A.kt$fun f()", 5),
	}
	path := filepath.Join(base, "kestrel-baseline.json")
	n, err := WriteBaseline(path, base, issues, false)
	if err != nil || n != 4 {
		t.Fatalf("wrote %d: %v", n, err)
	}
	text, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	want := `{
  "kestrelBaseline": 1,
  "issues": [
    {"rule":"custom:NoPrintln","file":"src/a/A.kt","signature":"A.kt$fun f()","count":2},
    {"rule":"custom:NoSleep","file":"src/a/A.kt","signature":"A.kt$fun f()"},
    {"rule":"custom:NoPrintln","file":"src/b/B.kt","signature":"B.kt$fun g()"}
  ]
}
`
	if string(text) != want {
		t.Fatalf("got\n%s\nwant\n%s", text, want)
	}
	// Deterministic: the same findings in another order write the same file.
	slices.Reverse(issues)
	if _, err := WriteBaseline(path, base, issues, false); err != nil {
		t.Fatal(err)
	}
	if again, _ := os.ReadFile(path); string(again) != want {
		t.Errorf("rewritten in another order:\n%s", again)
	}
	load := func() *Baseline {
		t.Helper()
		b, err := LoadBaseline(path, base)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	// Lines moved (an edit above the findings): still suppressed, nothing stale.
	b := load()
	moved := slices.Clone(issues)
	for i := range moved {
		moved[i].Line += 10
	}
	if left := WithoutBaselined(moved, b, false); len(left) != 0 {
		t.Errorf("not suppressed: %+v", left)
	}
	if stale := b.Stale(); len(stale) != 0 {
		t.Errorf("stale after a full match: %v", stale)
	}
	// One of the two NoPrintln findings in f is fixed, the one in g too: two stale entries.
	b = load()
	rest := []Issue{issues[0], issues[1]} // reversed: NoSleep in f, one NoPrintln in f
	if left := WithoutBaselined(rest, b, false); len(left) != 0 {
		t.Errorf("not suppressed: %+v", left)
	}
	wantStale := []string{`"custom:NoPrintln" "src/a/A.kt" "A.kt$fun f()"`, `"custom:NoPrintln" "src/b/B.kt" "B.kt$fun g()"`}
	if stale := b.Stale(); !slices.Equal(stale, wantStale) {
		t.Errorf("stale %q, want %q", stale, wantStale)
	}
	// A finding the run auto-corrected and wrote is gone: it uses no entry.
	b = load()
	fixed := issueAt(base, "src/b/B.kt", "NoPrintln", "B.kt$fun g()", 9)
	fixed.AutoCorrected = true
	if left := WithoutBaselined([]Issue{fixed}, b, true); len(left) != 0 {
		t.Errorf("an auto-corrected finding is still suppressed: %+v", left)
	}
	if stale := b.Stale(); !slices.Contains(stale, wantStale[1]) {
		t.Errorf("the entry of the fixed finding is not stale: %v", stale)
	}
	// ... and is not written to a new baseline.
	if n, err := WriteBaseline(path, base, []Issue{fixed}, true); err != nil || n != 0 {
		t.Errorf("wrote %d: %v", n, err)
	}
	// A finding in another file or of another rule is not suppressed.
	b = load()
	other := []Issue{issueAt(base, "src/a/Other.kt", "NoPrintln", "A.kt$fun f()", 3), issueAt(base, "src/a/A.kt", "NoExit", "A.kt$fun f()", 3)}
	if left := WithoutBaselined(other, b, false); len(left) != 2 {
		t.Errorf("suppressed: %+v", left)
	}
}

// A .xml path writes detekt's format (each id once), keeping its manually suppressed issues; a
// baseline of the other format is never overwritten.
func TestDetektBaselineWrite(t *testing.T) {
	base := t.TempDir()
	path := filepath.Join(base, "baseline.xml")
	manual := `<SmellBaseline>
  <ManuallySuppressedIssues>
    <ID>Kept:K.kt:x</ID>
  </ManuallySuppressedIssues>
  <CurrentIssues>
    <ID>Old:O.kt:y</ID>
  </CurrentIssues>
</SmellBaseline>
`
	if err := os.WriteFile(path, []byte(manual), 0o644); err != nil {
		t.Fatal(err)
	}
	issues := []Issue{
		issueAt(base, "A.kt", "R", "A.kt$fun f(a: List<Int>)", 1),
		issueAt(base, "A.kt", "R", "A.kt$fun f(a: List<Int>)", 2),
	}
	if _, err := WriteBaseline(path, base, issues, false); err != nil {
		t.Fatal(err)
	}
	text, _ := os.ReadFile(path)
	want := `<?xml version="1.0" ?>
<SmellBaseline>
  <ManuallySuppressedIssues>
    <ID>Kept:K.kt:x</ID>
  </ManuallySuppressedIssues>
  <CurrentIssues>
    <ID>R:A.kt:A.kt$fun f(a: List&lt;Int&gt;)</ID>
  </CurrentIssues>
</SmellBaseline>
`
	if string(text) != want {
		t.Fatalf("got\n%s\nwant\n%s", text, want)
	}
	b, err := LoadBaseline(path, base)
	if err != nil {
		t.Fatal(err)
	}
	if left := WithoutBaselined(slices.Clone(issues), b, false); len(left) != 0 {
		t.Errorf("not suppressed: %+v", left)
	}
	// The manual entry suppressed nothing in this run.
	if stale := b.Stale(); !slices.Equal(stale, []string{"Kept:K.kt:x"}) {
		t.Errorf("stale %v", stale)
	}
	native := filepath.Join(base, "kestrel-baseline.json")
	if _, err := WriteBaseline(native, base, issues, false); err != nil {
		t.Fatal(err)
	}
	if _, err := WriteBaseline(filepath.Join(base, "renamed.xml"), base, issues, false); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(native, filepath.Join(base, "native.xml")); err != nil {
		t.Fatal(err)
	}
	if _, err := WriteBaseline(filepath.Join(base, "native.xml"), base, issues, false); err == nil || !strings.Contains(err.Error(), "kestrel baseline") {
		t.Errorf("overwrote a kestrel baseline with detekt's format: %v", err)
	}
	if _, err := WriteBaseline(filepath.Join(base, "plain"), base, nil, false); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(base, "detekt.json"), []byte(manual), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := WriteBaseline(filepath.Join(base, "detekt.json"), base, issues, false); err == nil || !strings.Contains(err.Error(), "detekt baseline") {
		t.Errorf("overwrote a detekt baseline with kestrel's format: %v", err)
	}
}

func TestNativeBaselineRejectsMalformedDocuments(t *testing.T) {
	for _, bad := range []string{
		`{}`,
		`{"kestrelBaseline": 2, "issues": []}`,
		`{"kestrelBaseline": 1, "issues": [{"rule": "", "file": "A.kt", "signature": "x"}]}`,
		`{"kestrelBaseline": 1, "issues": [{"rule": "c:R", "file": "A.kt", "signature": "x", "count": -1}]}`,
		`{"kestrelBaseline": 1, "issues": [], "extra": 1}`,
		`{"kestrelBaseline": 1, "issues": []} {}`,
		`not json`,
	} {
		if _, err := parseNativeBaseline([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
	b, err := parseNativeBaseline([]byte(`{"kestrelBaseline": 1, "issues": []}`))
	if err != nil || len(b.entries) != 0 {
		t.Errorf("empty baseline: %v", err)
	}
}

// The same finding suppressed twice (two detekt tasks linting one file share the baseline) uses
// one entry: an entry of count 2 with one finding left stays half stale.
func TestBaselineCountsAFindingOnce(t *testing.T) {
	base := t.TempDir()
	path := filepath.Join(base, "kestrel-baseline.json")
	i := issueAt(base, "A.kt", "NoSleep", "Thread.sleep(10)", 3)
	if _, err := WriteBaseline(path, base, []Issue{i, issueAt(base, "A.kt", "NoSleep", "Thread.sleep(10)", 4)}, false); err != nil {
		t.Fatal(err)
	}
	b, err := LoadBaseline(path, base)
	if err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if !b.Suppresses(&i, false) {
			t.Fatal("not suppressed")
		}
	}
	if stale := b.Stale(); len(stale) != 1 {
		t.Errorf("stale %v, want one entry", stale)
	}
}

// Writing replaces the file through a temporary file: no temporary file is left behind, the
// mode is 0644, and a write that cannot happen leaves the old baseline as it was.
func TestWriteBaselineIsAtomic(t *testing.T) {
	base := t.TempDir()
	path := filepath.Join(base, "kestrel-baseline.json")
	issues := []Issue{issueAt(base, "A.kt", "NoSleep", "Thread.sleep(10)", 3)}
	for range 2 {
		if _, err := WriteBaseline(path, base, issues, false); err != nil {
			t.Fatal(err)
		}
	}
	entries, err := os.ReadDir(base)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 1 || entries[0].Name() != "kestrel-baseline.json" {
		t.Errorf("directory: %v", entries)
	}
	if info, err := os.Stat(path); err != nil || info.Mode().Perm() != 0o644 {
		t.Errorf("mode: %v %v", info, err)
	}
	before, _ := os.ReadFile(path)
	if err := os.Chmod(base, 0o555); err != nil {
		t.Fatal(err)
	}
	defer os.Chmod(base, 0o755)
	if _, err := WriteBaseline(path, base, nil, false); err == nil {
		t.Skip("the directory is writable anyway (running as root)")
	}
	if after, _ := os.ReadFile(path); string(after) != string(before) {
		t.Errorf("a failed write changed the baseline:\n%s", after)
	}
	if _, err := WriteBaseline(filepath.Join(base, "missing/dir/b.json"), base, issues, false); err == nil {
		t.Error("wrote into a missing directory")
	}
}
