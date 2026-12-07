package conformance

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/agatan/kestrel/internal/resolve/resolver"
)

// A FILE name becomes a path of a compiled module: it must stay inside the test.
func TestFileNamesStayInsideTheTest(t *testing.T) {
	for _, name := range []string{"../escape.kt", "a/../../escape.kt", "/tmp/escape.kt"} {
		if _, err := ParseTest("// FILE: "+name+"\nfun f() {}\n", "t.kt"); err == nil {
			t.Errorf("FILE %s: no error", name)
		}
	}
	if _, err := ParseTest("// FILE: a/b/C.java\nclass C {}\n", "t.kt"); err != nil {
		t.Errorf("FILE a/b/C.java: %v", err)
	}
}

// Only compilation errors (exit code 1) are cached as a module kotlinc rejects; a crash or a
// missing tool is an error of the run.
func TestCompilationErrorClassification(t *testing.T) {
	for code, want := range map[string]bool{"1": true, "2": false, "125": false} {
		err := exec.Command("sh", "-c", "exit "+code).Run()
		rejected, rest := compilationError(err)
		if rejected != want || (rest == nil) != want {
			t.Errorf("exit %s: rejected %v, error %v", code, rejected, rest)
		}
	}
	if rejected, err := compilationError(errors.New("exec: not found")); rejected || err == nil {
		t.Errorf("start failure: rejected %v, error %v", rejected, err)
	}
}

func TestBinaryModuleDependencyCycle(t *testing.T) {
	s := &Suite{Root: t.TempDir(), env: &Environment{modulesCache: t.TempDir()}}
	modules := []resolver.MemoryModule{{Name: "a", Dependencies: []int{1}}, {Name: "b", Dependencies: []int{0}}}
	if _, err := s.planBinaryModules("t.kt", "// MODULE: a(b)\n// MODULE: b(a)\n", modules, nil); err == nil {
		t.Error("no error for a dependency cycle")
	}
}

// An entry is published by an atomic rename and an entry published meanwhile is kept.
func TestModuleCachePublication(t *testing.T) {
	cache := t.TempDir()
	s := &Suite{Repo: t.TempDir(), env: &Environment{modulesCache: cache}, BuildModules: true}
	m := &binaryModule{name: "empty", key: "k"}
	if err := s.ensureModule(m); err != nil {
		t.Fatal(err)
	}
	dir := m.dir(cache)
	if state, err := publishedModule(dir); err != nil || state != moduleCompiled {
		t.Fatalf("state %v, %v", state, err)
	}
	marker := filepath.Join(dir, "classes", "published.class")
	if err := os.WriteFile(marker, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	// A second build (another process) finds the entry published and keeps it.
	if err := s.compileModule(m, dir); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(marker); err != nil {
		t.Errorf("published classes replaced: %v", err)
	}
	entries, err := os.ReadDir(cache)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 1 {
		t.Errorf("temporary directories left in the cache: %v", entries)
	}
	// A directory without a marker is no entry.
	if err := os.Mkdir(filepath.Join(cache, "partial"), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := publishedModule(filepath.Join(cache, "partial")); err == nil {
		t.Error("no error for an incomplete entry")
	}
}
