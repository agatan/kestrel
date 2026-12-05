package project

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func writeFiles(t *testing.T, dir string, names ...string) {
	t.Helper()
	for _, n := range names {
		p := filepath.Join(dir, n)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("package a\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// A model exported with source roots sees a file added after the export, and no longer lists a
// removed one, without Gradle; files outside the roots stay as exported; a model without roots
// (older plugins) keeps its static list.
func TestSourceRootsAreListedAtLoadTime(t *testing.T) {
	dir := t.TempDir()
	kotlin, java := filepath.Join(dir, "a/src/main/kotlin"), filepath.Join(dir, "a/src/main/java")
	writeFiles(t, dir, "a/src/main/kotlin/p/A.kt", "a/src/main/kotlin/p/B.kt", "a/src/main/java/p/J.java", "a/src/main/java/p/package-info.java")
	extra := filepath.Join(dir, "a/extra/X.kt")
	writeFiles(t, dir, "a/extra/X.kt")
	abs := func(rel string) string { return filepath.Join(dir, rel) }
	exported := []string{extra, abs("a/src/main/java/p/J.java"), abs("a/src/main/java/p/package-info.java"), abs("a/src/main/kotlin/p/A.kt"), abs("a/src/main/kotlin/p/B.kt")}
	out := abs("a/build/classes/kotlin/main")
	model := func(roots bool) string {
		c := map[string]any{"project": ":a", "projectDir": abs("a"), "task": "compileKotlin", "sources": exported,
			"libraries": []string{}, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}
		task := map[string]any{"project": ":a", "task": "detekt", "sources": []string{abs("a/src/main/kotlin/p/A.kt"), abs("a/src/main/kotlin/p/B.kt")}}
		if roots {
			c["sourceRoots"] = []SourceRoot{{Dir: kotlin, Extensions: []string{".kt"}}, {Dir: java, Extensions: []string{".java"}}}
			task["sourceRoots"] = []SourceRoot{{Dir: kotlin, Extensions: []string{".kt", ".kts"}}}
		}
		b, err := json.Marshal(map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{c}, "detekt": []any{task}})
		if err != nil {
			t.Fatal(err)
		}
		p := filepath.Join(dir, "model.json")
		if err := os.WriteFile(p, b, 0o644); err != nil {
			t.Fatal(err)
		}
		return p
	}
	// After the export: B.kt renamed to C.kt, a new Kotlin file and a new Java file, a backup
	// file Gradle's default excludes skip, and a file in a .git directory.
	if err := os.Rename(abs("a/src/main/kotlin/p/B.kt"), abs("a/src/main/kotlin/p/C.kt")); err != nil {
		t.Fatal(err)
	}
	writeFiles(t, dir, "a/src/main/kotlin/q/New.kt", "a/src/main/java/p/K.java", "a/src/main/kotlin/p/.#A.kt", "a/src/main/kotlin/.git/G.kt", "a/src/main/kotlin/p/notes.txt")

	m, err := LoadModel(model(true))
	if err != nil {
		t.Fatal(err)
	}
	// The detekt tasks keep their exported list until the lint asks for a listing.
	if got := m.Detekt[0].Sources; !slices.Equal(got, []string{abs("a/src/main/kotlin/p/A.kt"), abs("a/src/main/kotlin/p/B.kt")}) {
		t.Errorf("detekt sources listed by LoadModel: %v", got)
	}
	if err := m.ListDetektSources(); err != nil {
		t.Fatal(err)
	}
	p, err := FromModel(m)
	if err != nil {
		t.Fatal(err)
	}
	s := p.Sessions[0]
	wantKotlin := []string{extra, abs("a/src/main/kotlin/p/A.kt"), abs("a/src/main/kotlin/p/C.kt"), abs("a/src/main/kotlin/q/New.kt")}
	wantJava := []string{abs("a/src/main/java/p/J.java"), abs("a/src/main/java/p/K.java"), abs("a/src/main/java/p/package-info.java")}
	if !slices.Equal(s.KotlinSources, wantKotlin) || !slices.Equal(s.JavaSources, wantJava) {
		t.Errorf("kotlin %v\njava %v", s.KotlinSources, s.JavaSources)
	}
	if got := m.Detekt[0].Sources; !slices.Equal(got, []string{abs("a/src/main/kotlin/p/A.kt"), abs("a/src/main/kotlin/p/C.kt"), abs("a/src/main/kotlin/q/New.kt")}) {
		t.Errorf("detekt sources %v", got)
	}

	// Without roots the exported list is used, stale or not.
	m, err = LoadModel(model(false))
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(m.Compilations[0].Sources, exported) {
		t.Errorf("static sources changed: %v", m.Compilations[0].Sources)
	}
}

func TestListSourcesFollowsLinksOnceAndToleratesMissingRoots(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, "src/a/A.kt", "shared/S.kt")
	if err := os.Symlink(filepath.Join(dir, "shared"), filepath.Join(dir, "src/linked")); err != nil {
		t.Fatal(err)
	}
	// A cycle back to the root.
	if err := os.Symlink(filepath.Join(dir, "src"), filepath.Join(dir, "src/a/loop")); err != nil {
		t.Fatal(err)
	}
	got, err := ListSources(nil, []SourceRoot{{Dir: filepath.Join(dir, "src"), Extensions: []string{".kt"}}, {Dir: filepath.Join(dir, "missing"), Extensions: []string{".kt"}}})
	if err != nil {
		t.Fatal(err)
	}
	want := []string{filepath.Join(dir, "src/a/A.kt"), filepath.Join(dir, "src/linked/S.kt")}
	if !slices.Equal(got, want) {
		t.Errorf("%v, want %v", got, want)
	}
}

// Two links to the same directory both list its files, as Gradle's file trees do, whatever the
// order the directory listing returns them in; excluded directory names are not listed.
func TestListSourcesAliasesAndExcludedDirs(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, "shared/S.kt", "src/A.kt", "src/build/Gen.kt", "src/p/build/Deep.kt", "src/p/B.kt")
	for _, name := range []string{"src/z", "src/b"} {
		if err := os.Symlink(filepath.Join(dir, "shared"), filepath.Join(dir, name)); err != nil {
			t.Fatal(err)
		}
	}
	got, err := ListSources(nil, []SourceRoot{{Dir: filepath.Join(dir, "src"), Extensions: []string{".kt"}, ExcludeDirs: []string{"build"}}})
	if err != nil {
		t.Fatal(err)
	}
	want := []string{filepath.Join(dir, "src/A.kt"), filepath.Join(dir, "src/b/S.kt"), filepath.Join(dir, "src/p/B.kt"), filepath.Join(dir, "src/z/S.kt")}
	if !slices.Equal(got, want) {
		t.Errorf("%v, want %v", got, want)
	}
}
