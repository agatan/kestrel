package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/agatan/ktrs/internal/harness"
)

// --fix with two task groups on the same file: the second group lints what the first wrote, so
// both corrections end up in the file.
func TestFixOfTwoGroupsKeepsBothCorrections(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/Lib.kt")
	cfgA, cfgB := filepath.Join(dir, "a/detekt.yml"), filepath.Join(dir, "b/detekt.yml")
	only := func(rule string) string {
		return "ktlint:\n  active: true\n  " + rule + ":\n    active: true\n    autoCorrect: true\n"
	}
	for p, text := range map[string]string{
		src:  "package lib\n\nfun  f() = 1;\n",
		cfgA: only("NoMultipleSpaces"),
		// A typed rule: this group lints with the resolved tree, which is of the text before
		// the first group's fix.
		cfgB: only("NoSemicolons") + "complexity:\n  NamedArguments:\n    active: true\n",
	} {
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out := filepath.Join(dir, "lib/build/classes/kotlin/main")
	task := func(name, cfg string) map[string]any {
		return map[string]any{"project": ":lib", "task": name, "sources": []string{src}, "config": []string{cfg}, "buildUponDefaultConfig": false, "classpath": jars}
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9",
		"compilations": []any{map[string]any{"project": ":lib", "projectDir": filepath.Join(dir, "lib"), "task": "compileKotlin", "sources": []string{src},
			"libraries": jars, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}},
		"detekt": []any{task("detektMain", cfgA), task("detektTest", cfgB)},
	}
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
	var stdout, stderr bytes.Buffer
	if code := Run(dir, Options{Format: FormatText, Fix: true, Version: "test"}, &stdout, &stderr); code == 2 {
		t.Fatalf("exit 2\n%s", stderr.String())
	}
	got, err := os.ReadFile(src)
	if err != nil {
		t.Fatal(err)
	}
	if string(got) != "package lib\n\nfun f() = 1\n" {
		t.Errorf("fixed file %q\n%s", got, stderr.String())
	}
}
