package classpath

import (
	"archive/zip"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

type file struct {
	name, data string
	deflate    bool
}

func writeJar(t *testing.T, path string, files []file) string {
	t.Helper()
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	w := zip.NewWriter(f)
	for _, e := range files {
		method := zip.Store
		if e.deflate {
			method = zip.Deflate
		}
		fw, err := w.CreateHeader(&zip.FileHeader{Name: e.name, Method: method})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := fw.Write([]byte(e.data)); err != nil {
			t.Fatal(err)
		}
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	return path
}

func content(t *testing.T, r *Resource, err error) string {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
	if r == nil {
		return "<none>"
	}
	return string(r.Bytes)
}

func TestFirstWinsAndPackageListing(t *testing.T) {
	tmp := t.TempDir()
	a := writeJar(t, filepath.Join(tmp, "a.jar"), []file{
		{"p/A.class", "a-from-1", false}, {"p/B.class", "b-from-1", true}, {"META-INF/one.kotlin_module", "m1", false},
	})
	b := writeJar(t, filepath.Join(tmp, "b.jar"), []file{
		{"p/A.class", "a-from-2", false}, {"p/C.class", "c-from-2", false}, {"q/r/D.class", "d", false},
		{"kotlin/collections/collections.kotlin_builtins", "bi", false}, {"META-INF/two.kotlin_module", "m2", false},
	})
	dir := filepath.Join(tmp, "dir")
	if err := os.MkdirAll(filepath.Join(dir, "q/r"), 0o755); err != nil {
		t.Fatal(err)
	}
	for name, data := range map[string]string{"q/r/E.class": "e", "q/r/D.class": "d-from-dir"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(data), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	cp := New([]string{"/nonexistent/kestrel/x.jar", dir, a, b}, DefaultOptions())
	for class, want := range map[string]string{"p/A": "a-from-1", "p/C": "c-from-2", "q/r/D": "d-from-dir", "p/Z": "<none>", "Nope": "<none>"} {
		r, err := cp.FindClass(class, nil)
		if got := content(t, r, err); got != want {
			t.Errorf("%s: %q, want %q", class, got, want)
		}
	}
	if !cp.HasPackage("q") || !cp.HasPackage("q/r") || cp.HasPackage("z") {
		t.Error("HasPackage")
	}
	if got := cp.ClassesInPackage("p"); !slices.Equal(got, []string{"A", "B", "C"}) {
		t.Errorf("classes in p: %v", got)
	}
	if got := cp.ClassesInPackage("q/r"); !slices.Equal(got, []string{"D", "E"}) {
		t.Errorf("classes in q/r: %v", got)
	}
	var modules []string
	for _, m := range cp.KotlinModules() {
		modules = append(modules, m.Path)
	}
	if !slices.Equal(modules, []string{"META-INF/one.kotlin_module", "META-INF/two.kotlin_module"}) {
		t.Errorf("modules %v", modules)
	}
	bi, err := cp.FindKotlinBuiltins("kotlin/collections", nil)
	if got := content(t, bi, err); got != "bi" || bi.Root != 3 {
		t.Errorf("builtins %q in root %d", got, bi.Root)
	}
	errs, err := cp.RootErrors()
	if err != nil {
		t.Fatal(err)
	}
	if len(errs) != 1 || errs[0].Root != 0 {
		t.Errorf("root errors %v", errs)
	}
}

func TestSharedRootsOpenOnceAndKeepPerClasspathOrder(t *testing.T) {
	tmp := t.TempDir()
	a := writeJar(t, filepath.Join(tmp, "a.jar"), []file{{"p/A.class", "from-a", false}})
	b := writeJar(t, filepath.Join(tmp, "b.jar"), []file{{"p/A.class", "from-b", false}})
	cache := NewRootCache(DefaultOptions())
	ab := cache.Classpath([]string{a, b})
	ba := cache.Classpath([]string{b, a})
	ra, err := ab.FindClass("p/A", nil)
	if got := content(t, ra, err); got != "from-a" {
		t.Fatalf("ab: %q", got)
	}
	rb, err := ba.FindClass("p/A", nil)
	if got := content(t, rb, err); got != "from-b" {
		t.Fatalf("ba: %q", got)
	}
	if ra.RootKey != cache.Get(a).Key || rb.RootKey != cache.Get(b).Key || ra.RootKey == rb.RootKey {
		t.Fatal("root keys")
	}
	rootAB, err := ab.Root(0)
	if err != nil {
		t.Fatal(err)
	}
	rootBA, err := ba.Root(1)
	if err != nil {
		t.Fatal(err)
	}
	if rootAB != rootBA {
		t.Fatal("a shared root was opened twice")
	}
}

func TestClasspathFindsJDKClasses(t *testing.T) {
	var image string
	for _, home := range []string{os.Getenv("JAVA_HOME"), "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"} {
		if p := filepath.Join(home, "lib/modules"); home != "" {
			if _, err := os.Stat(p); err == nil {
				image = p
				break
			}
		}
	}
	if image == "" {
		t.Skip("no JDK image found (set JAVA_HOME)")
	}
	cp := New([]string{image}, DefaultOptions())
	if r, err := cp.FindClass("java/lang/String", nil); err != nil || r == nil {
		t.Fatal(r, err)
	}
	if !slices.Contains(cp.ClassesInPackage("java/util"), "ArrayList") || !cp.HasPackage("java") {
		t.Fatal("java/util listing")
	}
	_, im, module, ok := cp.PackageModule("java/util/concurrent")
	if !ok || module != "java.base" {
		t.Fatal(module, ok)
	}
	if exported, ok, err := im.IsPackageExported("java/util/concurrent", ""); !exported || !ok || err != nil {
		t.Fatal(exported, ok, err)
	}
	if errs, err := cp.RootErrors(); err != nil || len(errs) != 0 {
		t.Fatal(errs, err)
	}
}

// The table of recently read jar entries keeps no entry over its per-entry bound and stays
// within its total bound, whatever is read.
func TestRecentEntriesBounded(t *testing.T) {
	maxEntry, maxTotal := recentEntryMaxBytes, recentMaxBytes
	recentEntryMaxBytes, recentMaxBytes = 1000, 4000+recentBytes.Load()
	t.Cleanup(func() { recentEntryMaxBytes, recentMaxBytes = maxEntry, maxTotal })

	path := filepath.Join(t.TempDir(), "a.jar")
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	w := zip.NewWriter(f)
	contents := map[string][]byte{"big.class": make([]byte, 5000)}
	for i := range 20 {
		contents["c"+string(rune('a'+i))+".class"] = slices.Repeat([]byte{byte(i)}, 900)
	}
	for name, b := range contents {
		e, err := w.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := e.Write(b); err != nil {
			t.Fatal(err)
		}
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	root, err := OpenRoot(path, DefaultOptions())
	if err != nil {
		t.Fatal(err)
	}
	for round := range 2 {
		for name, want := range contents {
			got, ok, err := root.Read(name, nil)
			if err != nil || !ok || !slices.Equal(got, want) {
				t.Fatalf("round %d: %s: ok %v err %v, %d bytes, want %d", round, name, ok, err, len(got), len(want))
			}
		}
		if n := recentBytes.Load(); n > recentMaxBytes {
			t.Fatalf("round %d: %d bytes kept, bound %d", round, n, recentMaxBytes)
		}
	}
	for i := range recentEntries {
		if e := recentEntries[i].Load(); e != nil && e.root == root && len(e.data) > recentEntryMaxBytes {
			t.Fatalf("an entry of %d bytes is kept (bound %d)", len(e.data), recentEntryMaxBytes)
		}
	}
}
