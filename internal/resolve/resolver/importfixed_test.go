package resolver

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/agatan/ktrs/internal/sema"
)

// A library member import reads only fixed state when its class and the classes around it are
// library classes whose JVM supertypes, transitively, are no classes of the project's sources
// (Wave 3 B4). A jar class extending a class the sources declare (resolution is source first,
// so its members include the source ones) is not; neither is a class without a class file.
func TestLibraryMemberImportFixed(t *testing.T) {
	home := os.Getenv("JAVA_HOME")
	if home == "" {
		home = "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"
	}
	javac, image := filepath.Join(home, "bin/javac"), filepath.Join(home, "lib/modules")
	if exec.Command(javac, "-version").Run() != nil {
		t.Skip("no javac (JAVA_HOME)")
	}
	dir := t.TempDir()
	out := filepath.Join(dir, "out")
	sources := map[string]string{
		"p/JBase.java":  "package p; public class JBase { public int f() { return 0; } }",
		"lib/Ext.java":  "package lib; public class Ext extends p.JBase { public static int g() { return 1; } public static class In {} }",
		"lib/Pure.java": "package lib; public class Pure { public static int g() { return 1; } public static class In {} }",
		"lib/Sub.java":  "package lib; public class Sub extends Ext {}",
	}
	args := []string{"-d", out}
	for name, text := range sources {
		path := filepath.Join(dir, "src", name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		args = append(args, path)
	}
	if b, err := exec.Command(javac, args...).CombinedOutput(); err != nil {
		t.Fatalf("javac: %v\n%s", err, b)
	}
	// p.JBase is the project's (Kotlin) class at analysis time.
	if err := os.RemoveAll(filepath.Join(out, "p")); err != nil {
		t.Fatal(err)
	}
	p, err := BuildMemoryProject([]MemoryModule{{Name: "m", Language: DefaultLanguageVersionSettings(),
		Files: []MemoryFile{{Name: "a.kt", Text: "package p\nopen class JBase { open fun f() = 1 }\n"}}}},
		[]string{out, image}, HarnessOptions{})
	if err != nil {
		t.Fatal(err)
	}
	r := p.Resolver
	for _, c := range []struct {
		class string
		fixed bool
	}{
		{"lib/Pure", true},
		{"lib/Pure.In", true},
		{"java/util/Locale", true},
		{"lib/Ext", false},     // extends the source class p.JBase
		{"lib/Ext.In", false},  // inside such a class
		{"lib/Sub", false},     // extends it transitively
		{"lib/Missing", false}, // no class file
		{"p/JBase", false},     // the source class itself
	} {
		if got := r.libraryMemberImportFixed(0, sema.ParseClassId(c.class)); got != c.fixed {
			t.Errorf("%s: fixed %v, want %v", c.class, got, c.fixed)
		}
	}
}
