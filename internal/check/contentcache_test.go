package check

import (
	"archive/zip"
	"bytes"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"
)

// writeJar writes a jar holding one resource of the given text.
func writeJar(t *testing.T, path, text string) {
	t.Helper()
	writeJarAt(t, path, text, time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC))
}

// writeJarAt writes a jar holding one resource of the given text, modified at the given time.
func writeJarAt(t *testing.T, path, text string, modified time.Time) {
	t.Helper()
	var buf bytes.Buffer
	z := zip.NewWriter(&buf)
	w, err := z.CreateHeader(&zip.FileHeader{Name: "META-INF/example.txt", Method: zip.Deflate, Modified: modified})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.WriteString(w, text); err != nil {
		t.Fatal(err)
	}
	if err := z.Close(); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
}

func copyFile(t *testing.T, from, to string) {
	t.Helper()
	b, err := os.ReadFile(from)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Dir(to), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(to, b, 0o644); err != nil {
		t.Fatal(err)
	}
}

// writeBinaryProject is writeProject with every binary classpath entry inside the project: the
// library jars copied to libs/, a jar of its own (libs/extra.jar) and a class directory
// (extra/classes) on app's classpath.
func writeBinaryProject(t *testing.T) (dir, libFile string) {
	t.Helper()
	dir, libFile = writeProject(t, "package lib\n\nfun answer(): Int { return 42 }\n")
	extraJar := filepath.Join(dir, "libs/extra.jar")
	writeJar(t, extraJar, "A")
	classes := filepath.Join(dir, "extra/classes")
	copyFile(t, filepath.Join(dir, "lib/src/Lib.kt"), filepath.Join(classes, "example/Marker.class"))
	editModel(t, dir, func(m map[string]any) {
		for i, c := range m["compilations"].([]any) {
			c := c.(map[string]any)
			var libs []string
			for _, l := range c["libraries"].([]any) {
				l := l.(string)
				if strings.HasSuffix(l, ".jar") {
					local := filepath.Join(dir, "libs", filepath.Base(l))
					copyFile(t, l, local)
					l = local
				}
				libs = append(libs, l)
			}
			if i == 1 {
				libs = append(libs, extraJar, classes)
			}
			c["libraries"] = libs
		}
	})
	return dir, libFile
}

func explainCheck(t *testing.T, dir string) (string, string) {
	t.Helper()
	var out, errOut bytes.Buffer
	Run(dir, Options{Format: FormatText, TypesOnly: true, ExplainCache: true, Version: "test"}, &out, &errOut)
	return out.String(), errOut.String()
}

// explanation is the --explain-cache lines of stderr.
func explanation(stderr string) string {
	var lines []string
	for _, l := range strings.Split(stderr, "\n") {
		if strings.HasPrefix(l, "cache: ") && !strings.Contains(l, "sessions analyzed") {
			lines = append(lines, l)
		}
	}
	return strings.Join(lines, "\n")
}

// touchAll sets the modification time of every file under dir (the jars, the .class file, the
// sources) as a cache restored on a fresh CI runner has them.
func touchAll(t *testing.T, dir string, at time.Time) {
	t.Helper()
	err := filepath.WalkDir(dir, func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || strings.Contains(p, filepath.Join("build", "kestrel")) {
			return err
		}
		return os.Chtimes(p, at, at)
	})
	if err != nil {
		t.Fatal(err)
	}
}

// New modification times of unchanged files (a restored cache, a fresh checkout, a Gradle
// build-cache hit) are no reason to check a session again.
func TestTouchedInputsHitTheCache(t *testing.T) {
	requireJdk(t)
	dir, _ := writeBinaryProject(t)
	out, errOut := explainCheck(t, dir)
	if analyzed(t, errOut) != "2/2" {
		t.Fatalf("cold:\n%s", errOut)
	}
	touchAll(t, dir, time.Now().Add(-time.Hour))
	out2, errOut := explainCheck(t, dir)
	if got, want := explanation(errOut), "cache: 2 hits, 0 misses of 2 sessions"; got != want || analyzed(t, errOut) != "0/2" || out2 != out {
		t.Fatalf("after touching every input: %q, want %q\n%s", got, want, errOut)
	}
}

// A changed input misses exactly the sessions that see it, and --explain-cache names it.
func TestChangedInputsAreExplained(t *testing.T) {
	requireJdk(t)
	dir, libFile := writeBinaryProject(t)
	explainCheck(t, dir)
	for _, c := range []struct {
		name, want string
		edit       func()
	}{
		{"unchanged", "cache: 2 hits, 0 misses of 2 sessions", func() {}},
		{"body edit", "cache: 1 hits, 1 misses of 2 sessions\ncache: session :lib:compileKotlin: miss (source changed: lib/src/Lib.kt)", func() {
			if err := os.WriteFile(libFile, []byte("package lib\n\nfun answer(): Int { return 41 }\n"), 0o644); err != nil {
				t.Fatal(err)
			}
		}},
		{"jar edit", "cache: 1 hits, 1 misses of 2 sessions\ncache: session :app:compileKotlin: miss (classpath changed: libs/extra.jar)", func() {
			writeJar(t, filepath.Join(dir, "libs/extra.jar"), "B")
		}},
		{"class edit", "cache: 1 hits, 1 misses of 2 sessions\ncache: session :app:compileKotlin: miss (classpath changed: extra/classes)", func() {
			path := filepath.Join(dir, "extra/classes/example/Marker.class")
			b, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			b[0]++
			if err := os.WriteFile(path, b, 0o644); err != nil {
				t.Fatal(err)
			}
		}},
		{"signature edit", "cache: 0 hits, 2 misses of 2 sessions\ncache: session :lib:compileKotlin: miss (source changed: lib/src/Lib.kt)\ncache: session :app:compileKotlin: miss (upstream export changed: :lib:compileKotlin)", func() {
			if err := os.WriteFile(libFile, []byte("package lib\n\nfun answer(): String { return \"42\" }\n"), 0o644); err != nil {
				t.Fatal(err)
			}
		}},
	} {
		c.edit()
		_, errOut := explainCheck(t, dir)
		if got := explanation(errOut); got != c.want {
			t.Errorf("%s: got\n%s\nwant\n%s\n(stderr:\n%s)", c.name, got, c.want, errOut)
		}
	}
}

// A path whose metadata is the recorded one is not read: its recorded content key is reused.
func TestBinaryKeysReuseTheIndex(t *testing.T) {
	dir := t.TempDir()
	jar := filepath.Join(dir, "a.jar")
	writeJar(t, jar, "A")
	meta, _, err := treeMetadata(jar)
	if err != nil {
		t.Fatal(err)
	}
	recorded := Key{1}
	b, err := binaryKeys([]string{jar}, map[string]knownFile{jar: {meta, recorded}})
	if err != nil {
		t.Fatal(err)
	}
	if b.keys[jar] != recorded || b.hashed != 0 {
		t.Fatalf("matching metadata: key %v, %d hashed; want the recorded key, none hashed", b.keys[jar], b.hashed)
	}
	b, err = binaryKeys([]string{jar}, map[string]knownFile{jar: {Key{2}, recorded}})
	if err != nil {
		t.Fatal(err)
	}
	if want, _ := treeContent(jar); b.keys[jar] != want || b.hashed != 1 {
		t.Fatalf("changed metadata: key %v, %d hashed; want the content key %v, 1 hashed", b.keys[jar], b.hashed, want)
	}
}

// Many jars and class directories hashed in parallel (go test -race) get the keys a sequential
// hash gives, and a directory's key is of its contents, not of where it is.
func TestBinaryKeysInParallel(t *testing.T) {
	dir := t.TempDir()
	var paths []string
	for i := range 64 {
		jar := filepath.Join(dir, fmt.Sprintf("j%d.jar", i))
		writeJar(t, jar, fmt.Sprint(i%8))
		classes := filepath.Join(dir, fmt.Sprintf("c%d", i))
		for j := range 4 {
			if err := os.MkdirAll(filepath.Join(classes, "p"), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(classes, "p", fmt.Sprintf("C%d.class", j)), []byte(fmt.Sprint(i%8, j)), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		paths = append(paths, jar, classes)
	}
	b, err := binaryKeys(paths, nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, p := range paths {
		want, err := treeContent(p)
		if err != nil {
			t.Fatal(err)
		}
		if b.keys[p] != want {
			t.Errorf("%s: parallel key %v, sequential %v", p, b.keys[p], want)
		}
	}
	if b.keys[filepath.Join(dir, "c1")] != b.keys[filepath.Join(dir, "c9")] || b.keys[filepath.Join(dir, "j1.jar")] != b.keys[filepath.Join(dir, "j9.jar")] {
		t.Error("equal contents at different paths have different keys")
	}
	if b.keys[filepath.Join(dir, "c1")] == b.keys[filepath.Join(dir, "c2")] {
		t.Error("different contents have the same key")
	}
}

// A jar repacked from the same files with new entry times (Gradle's jar task on a fresh runner)
// has the key it had; a corrupt jar is keyed by its bytes.
func TestJarKeysIgnoreEntryTimes(t *testing.T) {
	dir := t.TempDir()
	a, b, c := filepath.Join(dir, "a.jar"), filepath.Join(dir, "b.jar"), filepath.Join(dir, "c.jar")
	writeJarAt(t, a, "A", time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC))
	writeJarAt(t, b, "A", time.Date(2026, 6, 1, 0, 0, 0, 0, time.UTC))
	if err := os.WriteFile(c, []byte("not a zip"), 0o644); err != nil {
		t.Fatal(err)
	}
	ka, errA := treeContent(a)
	kb, errB := treeContent(b)
	_, errC := treeContent(c)
	if err := errors.Join(errA, errB, errC); err != nil {
		t.Fatal(err)
	}
	if ka != kb {
		t.Error("the same entries packed at another time have another key")
	}
}

// A FIFO in a class directory is hashed by its kind, never read (reading one blocks).
func TestTreeKeysSkipNonRegularFiles(t *testing.T) {
	dir := t.TempDir()
	if err := syscall.Mkfifo(filepath.Join(dir, "pipe"), 0o644); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() {
		_, err := treeContent(dir)
		done <- err
	}()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("treeContent blocked on a FIFO")
	}
}

// A memo saved while types.json was not written keeps the contents types.json was computed from:
// a changed path keeps its previous row, a path without one is left out.
func TestPinnedMemoKeepsTheCachedSnapshot(t *testing.T) {
	previous := map[string]knownFile{"same": {Key{1}, Key{10}}, "changed": {Key{2}, Key{20}}}
	known := map[string]knownFile{"same": {Key{1}, Key{10}}, "changed": {Key{3}, Key{30}}, "new": {Key{4}, Key{40}}}
	got := pinned(known, previous)
	want := map[string]knownFile{"same": {Key{1}, Key{10}}, "changed": {Key{2}, Key{20}}}
	if len(got) != len(want) || got["same"] != want["same"] || got["changed"] != want["changed"] {
		t.Fatalf("pinned = %v, want %v", got, want)
	}
}
