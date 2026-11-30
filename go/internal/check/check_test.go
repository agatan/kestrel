package check

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/oracle"
)

// requireJdk sets JAVA_HOME to the default JDK of the oracle tests when it is unset, and skips
// without a JDK.
func requireJdk(t *testing.T) {
	t.Helper()
	if os.Getenv("JAVA_HOME") == "" {
		if home := "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"; fileExists(filepath.Join(home, "lib/modules")) {
			t.Setenv("JAVA_HOME", home)
		}
	}
	if JdkImage() == "" {
		t.Skip("no JDK (JAVA_HOME)")
	}
}

func fileExists(p string) bool {
	_, err := os.Stat(p)
	return err == nil
}

func TestLineColCountsUTF16(t *testing.T) {
	text := []byte("a\nx𝕏é = 1")
	// 𝕏 is two UTF-16 units, é one: the `=` is column 6 of line 2.
	if l, c := lineCol(text, strings.Index(string(text), "=")); l != 2 || c != 6 {
		t.Errorf("lineCol = %d:%d, want 2:6", l, c)
	}
}

func TestComparePathsByComponents(t *testing.T) {
	if comparePaths("a/b", "a-b") >= 0 {
		t.Error("a/b must sort before a-b, as Rust's Path")
	}
}

func abiOf(t *testing.T, src string) Key {
	t.Helper()
	tree, err := parse("a.kt", []byte(src))
	if err != nil {
		t.Fatal(err)
	}
	return abiKey(tree)
}

// The declaration-level key ignores what dependents cannot observe: block bodies, bodies of
// functions with a declared type, initializers of typed properties, comments.
func TestAbiKey(t *testing.T) {
	base := abiOf(t, "fun f(): Int { return 1 }\nval p: Int = 1\nfun g() = 1\n")
	for _, c := range []struct {
		src  string
		same bool
	}{
		{"fun f(): Int { return 2 } // edited\nval p: Int = 2\nfun g() = 1\n", true},
		{"fun f(): Long { return 1 }\nval p: Int = 1\nfun g() = 1\n", false},
		{"fun f(): Int { return 1 }\nval p: Int = 1\nfun g() = \"\"\n", false},
		{"fun f(): Int { contract { }; return 1 }\nval p: Int = 1\nfun g() = 1\n", false},
	} {
		if got := abiOf(t, c.src) == base; got != c.same {
			t.Errorf("%q: same key %v, want %v", c.src, got, c.same)
		}
	}
}

// project writes a two-compilation model (lib, app depending on lib) into a temporary
// directory; app assigns lib.answer() to a String.
func writeProject(t *testing.T, libSource string) (dir, libFile string) {
	t.Helper()
	jars := oracle.KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
	}
	dir = t.TempDir()
	libFile = filepath.Join(dir, "lib/src/Lib.kt")
	appFile := filepath.Join(dir, "app/src/App.kt")
	for path, text := range map[string]string{libFile: libSource, appFile: "package app\n\nfun main() {\n    val s: String = lib.answer()\n}\n"} {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	libOut := filepath.Join(dir, "lib/build/classes/kotlin/main")
	compilation := func(name string, sources, libraries []string, out string) map[string]any {
		return map[string]any{"project": ":" + name, "projectDir": filepath.Join(dir, name), "task": "compileKotlin", "sources": sources,
			"libraries": libraries, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "detekt": []any{}, "compilations": []any{
		compilation("lib", []string{libFile}, jars, libOut),
		compilation("app", []string{appFile}, append([]string{libOut}, jars...), filepath.Join(dir, "app/build/classes/kotlin/main")),
	}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, "build/ktrs"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/ktrs/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	return dir, libFile
}

var analyzedLine = regexp.MustCompile(`cache: (\d+)/(\d+) sessions analyzed`)

func runCheck(t *testing.T, dir string, f Format) (int, string, string) {
	t.Helper()
	var out, errOut bytes.Buffer
	code := Run(dir, Options{Format: f, TypesOnly: true, Version: "test"}, &out, &errOut)
	return code, out.String(), errOut.String()
}

func analyzed(t *testing.T, stderr string) string {
	t.Helper()
	m := analyzedLine.FindStringSubmatch(stderr)
	if m == nil {
		t.Fatalf("no cache line in:\n%s", stderr)
	}
	return m[1] + "/" + m[2]
}

func TestCheckProjectEndToEnd(t *testing.T) {
	requireJdk(t)
	dir, libFile := writeProject(t, "package lib\n\nfun answer(): Int { return 42 }\n")
	code, out, errOut := runCheck(t, dir, FormatText)
	appFile := filepath.Join(dir, "app/src/App.kt")
	// Before 2.5 (the ported compiler) the mismatch is reported on the `=`.
	want := fmt.Sprintf("e: file://%s:4:19 Initializer type mismatch: expected 'String', actual 'Int'.\n", appFile)
	if code != 1 || out != want || analyzed(t, errOut) != "2/2" {
		t.Fatalf("cold: code %d, stdout %q (want %q)\n%s", code, out, want, errOut)
	}
	// Unchanged: every report comes from the cache, the output is the same.
	code2, out2, errOut := runCheck(t, dir, FormatText)
	if code2 != 1 || out2 != out || analyzed(t, errOut) != "0/2" {
		t.Fatalf("unchanged: code %d, stdout %q\n%s", code2, out2, errOut)
	}
	// A body edit of lib re-checks lib only.
	if err := os.WriteFile(libFile, []byte("package lib\n\nfun answer(): Int { return 41 }\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	code3, out3, errOut := runCheck(t, dir, FormatText)
	if code3 != 1 || out3 != out || analyzed(t, errOut) != "1/2" {
		t.Fatalf("body edit: code %d, stdout %q\n%s", code3, out3, errOut)
	}
	// A signature edit re-checks both: the error is gone.
	if err := os.WriteFile(libFile, []byte("package lib\n\nfun answer(): String { return \"42\" }\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	code4, out4, errOut := runCheck(t, dir, FormatJSON)
	if code4 != 0 || analyzed(t, errOut) != "2/2" {
		t.Fatalf("signature edit: code %d, stdout %q\n%s", code4, out4, errOut)
	}
	var doc document
	if err := json.Unmarshal([]byte(out4), &doc); err != nil || doc.ExitCode != 0 || len(doc.Diagnostics) != 0 || doc.Version != "test" {
		t.Fatalf("JSON: %v %+v", err, doc)
	}
}

// Without --types-only the lint is asked for, which the Go port does not have: never a pass.
func TestCheckWithoutTypesOnlyIsNotAPass(t *testing.T) {
	requireJdk(t)
	dir, _ := writeProject(t, "package lib\n\nfun answer(): String = \"\"\n")
	var out, errOut bytes.Buffer
	if code := Run(dir, Options{Format: FormatText, Version: "test"}, &out, &errOut); code != 2 || !strings.Contains(errOut.String(), "the lint (detekt and ktlint) is not ported") {
		t.Fatalf("code %d\n%s", code, errOut.String())
	}
}

// editModel rewrites build/ktrs/model.json of dir with f.
func editModel(t *testing.T, dir string, f func(m map[string]any)) {
	t.Helper()
	path := filepath.Join(dir, "build/ktrs/model.json")
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var m map[string]any
	if err := json.Unmarshal(b, &m); err != nil {
		t.Fatal(err)
	}
	f(m)
	if b, err = json.Marshal(m); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, b, 0o644); err != nil {
		t.Fatal(err)
	}
}

// The settings, plugins and classpath of a dependency are part of its dependents' keys: a
// language setting of lib changes what app sees of it.
func TestCacheKeyCoversDependencySettings(t *testing.T) {
	requireJdk(t)
	dir, _ := writeProject(t, "package lib\n\nfun answer(): Int { return 42 }\n")
	runCheck(t, dir, FormatText)
	editModel(t, dir, func(m map[string]any) {
		lib := m["compilations"].([]any)[0].(map[string]any)
		lib["freeCompilerArgs"] = []string{"-XXLanguage:+ContextParameters"}
	})
	_, _, errOut := runCheck(t, dir, FormatText)
	if got := analyzed(t, errOut); got != "2/2" {
		t.Fatalf("after a settings change of lib: %s sessions analyzed, want 2/2\n%s", got, errOut)
	}
}

// A damaged cache (a null report) is a cache miss, not a crash.
func TestDamagedCacheIsAMiss(t *testing.T) {
	requireJdk(t)
	dir, _ := writeProject(t, "package lib\n\nfun answer(): Int { return 42 }\n")
	code, out, _ := runCheck(t, dir, FormatText)
	path := filepath.Join(dir, "build/ktrs/go-cache/types.json")
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var types map[string]any
	if err := json.Unmarshal(b, &types); err != nil {
		t.Fatal(err)
	}
	for _, s := range types["sessions"].([]any) {
		s.(map[string]any)["report"] = nil
	}
	if b, err = json.Marshal(types); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, b, 0o644); err != nil {
		t.Fatal(err)
	}
	code2, out2, errOut := runCheck(t, dir, FormatText)
	if code2 != code || out2 != out || analyzed(t, errOut) != "2/2" {
		t.Fatalf("damaged cache: code %d, stdout %q\n%s", code2, out2, errOut)
	}
}

// Cache files are replaced, never written through a symbolic link.
func TestCacheWritesDoNotFollowSymlinks(t *testing.T) {
	requireJdk(t)
	dir, _ := writeProject(t, "package lib\n\nfun answer(): Int { return 42 }\n")
	victim := filepath.Join(t.TempDir(), "victim")
	if err := os.WriteFile(victim, []byte("keep"), 0o644); err != nil {
		t.Fatal(err)
	}
	cache := filepath.Join(dir, "build/ktrs/go-cache")
	if err := os.MkdirAll(cache, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(victim, filepath.Join(cache, "types.json")); err != nil {
		t.Fatal(err)
	}
	runCheck(t, dir, FormatText)
	if b, err := os.ReadFile(victim); err != nil || string(b) != "keep" {
		t.Fatalf("the symlink target was written: %q %v", b, err)
	}
	if info, err := os.Lstat(filepath.Join(cache, "types.json")); err != nil || info.Mode()&os.ModeSymlink != 0 {
		t.Fatalf("types.json is still a symlink: %v", err)
	}
}

// A class directory with a symbolic link loop has a finite metadata key.
func TestStatKeyOfASymlinkLoop(t *testing.T) {
	dir := t.TempDir()
	if err := os.Symlink(dir, filepath.Join(dir, "loop")); err != nil {
		t.Fatal(err)
	}
	if _, err := statKey(dir); err != nil {
		t.Fatal(err)
	}
}

type failingWriter struct{}

func (failingWriter) Write([]byte) (int, error) { return 0, os.ErrClosed }

// A report that cannot be written is never a pass (a diagnostic is printed, so text output
// writes too).
func TestOutputWriteErrorIsExit2(t *testing.T) {
	requireJdk(t)
	dir, _ := writeProject(t, "package lib\n\nfun answer(): Int = 1\n")
	var errOut bytes.Buffer
	for _, f := range []Format{FormatText, FormatJSON} {
		if code := Run(dir, Options{Format: f, TypesOnly: true, Version: "test"}, failingWriter{}, &errOut); code != 2 {
			t.Errorf("format %v: exit %d, want 2\n%s", f, code, errOut.String())
		}
	}
}
