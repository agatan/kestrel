package check

import (
	"os"
	"path/filepath"
	"testing"
)

// A lint source whose text is not the content its fingerprint was computed of (the file
// changed during the run) is marked changed, and its result is not cached; a file rewritten
// by --fix is expected to differ.
func TestLintSourcesDetectContentChangedAfterFingerprint(t *testing.T) {
	dir := t.TempDir()
	same, edited, fixed := filepath.Join(dir, "a.kt"), filepath.Join(dir, "b.kt"), filepath.Join(dir, "c.kt")
	for _, p := range []string{same, edited, fixed} {
		if err := os.WriteFile(p, []byte("fun f() {}\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	key := newHasher("content").bytes([]byte("fun f() {}\n")).finish()
	keys := map[string]Key{same: key, edited: key, fixed: key}
	if err := os.WriteFile(edited, []byte("fun g() {}\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(fixed, []byte("fun h() {}\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	sources, err := groupSources([]string{same, edited, fixed}, nil, map[string]bool{fixed: true}, keys)
	if err != nil {
		t.Fatal(err)
	}
	if sources[0].changed || !sources[1].changed || sources[2].changed {
		t.Fatalf("changed: %v %v %v, want false true false", sources[0].changed, sources[1].changed, sources[2].changed)
	}
	if contentChanged(nil, same, []byte("x")) {
		t.Error("a file without a fingerprint reported changed")
	}
}
