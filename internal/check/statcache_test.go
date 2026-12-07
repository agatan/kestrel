package check

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/agatan/kestrel/internal/project"
)

// A jar rewritten with the same size and modification time (a CI checkout or cache restore with
// fixed timestamps) keeps its recorded content key when the stat memo is trusted; without it
// (--no-stat-cache, CI=true) its contents are hashed and the session's inputs change.
func TestNoStatCacheHashesBinaryContents(t *testing.T) {
	dir := t.TempDir()
	jar := filepath.Join(dir, "a.jar")
	past := time.Now().Add(-time.Hour)
	write := func(entry string) {
		t.Helper()
		writeJar(t, jar, entry)
		if err := os.Chtimes(jar, past, past); err != nil {
			t.Fatal(err)
		}
	}
	p := &project.Project{Sessions: []*project.Session{{Name: "s", BinaryClasspath: []string{jar}}}}
	write("A")
	first, err := fingerprints(p, "", nil, &store{}, true)
	if err != nil {
		t.Fatal(err)
	}
	st := &store{binaries: first.binaries.known}

	write("B")
	trusted, err := fingerprints(p, "", nil, st, true)
	if err != nil {
		t.Fatal(err)
	}
	if trusted.binaries.keys[jar] != first.binaries.keys[jar] {
		t.Fatal("the stat memo did not apply: the test does not reproduce a same-size, same-mtime rewrite")
	}
	hashed, err := fingerprints(p, "", nil, st, false)
	if err != nil {
		t.Fatal(err)
	}
	want, err := treeContent(jar)
	if err != nil {
		t.Fatal(err)
	}
	if hashed.binaries.keys[jar] != want || want == first.binaries.keys[jar] {
		t.Fatalf("without the stat memo: key %v, want the new content key %v", hashed.binaries.keys[jar], want)
	}
	if hashed.sessions[0] == first.sessions[0] {
		t.Fatal("the session inputs did not change with the jar")
	}
}
