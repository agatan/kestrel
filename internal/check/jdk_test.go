package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// Without a JDK every java.* reference would be a false error: kestrel check exits 2 before
// checking, and says how to point it at one.
func TestNoJdkIsExit2(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "app/src/App.kt")
	if err := os.MkdirAll(filepath.Dir(src), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(src, []byte("package com.example\n\nfun f(): String = java.io.File(\"x\").name\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	out := filepath.Join(dir, "app/build/classes/kotlin/main")
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "detekt": []any{}, "compilations": []any{
		map[string]any{"project": ":app", "projectDir": filepath.Join(dir, "app"), "task": "compileKotlin", "sources": []string{src},
			"libraries": []string{}, "friendPaths": []string{}, "destination": out, "outputs": []string{out}},
	}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, "build/kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/kestrel/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	notJdk := t.TempDir()
	// lib/modules must be the image file, not a directory.
	dirJdk := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dirJdk, "lib", "modules"), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		name, javaHome, jdkHome, want string
	}{
		{"JAVA_HOME not a JDK", notJdk, "", "JAVA_HOME=" + notJdk + " is not a JDK"},
		{"--jdk-home not a JDK", "", notJdk, "--jdk-home " + notJdk + " is not a JDK"},
		{"JAVA_HOME lib/modules a directory", dirJdk, "", "JAVA_HOME=" + dirJdk + " is not a JDK"},
		{"--jdk-home lib/modules a directory", "", dirJdk, "is not a regular file"},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Setenv("JAVA_HOME", c.javaHome)
			for _, f := range []Format{FormatText, FormatJSON} {
				var stdout, stderr bytes.Buffer
				code := Run(dir, Options{Format: f, TypesOnly: true, JdkHome: c.jdkHome, Version: "test"}, &stdout, &stderr)
				if code != 2 || !strings.Contains(stderr.String(), c.want) || strings.Contains(stderr.String(), "unresolved") {
					t.Fatalf("format %v: exit %d, stderr %q, want exit 2 and %q", f, code, stderr.String(), c.want)
				}
				if f == FormatJSON && !strings.Contains(stdout.String(), `"exitCode": 2`) {
					t.Errorf("JSON report without exit code 2: %s", stdout.String())
				}
			}
		})
	}
	// No JDK anywhere (no JAVA_HOME, no java on PATH): only where the system has no default JDK
	// that /usr/libexec/java_home would find.
	t.Run("no JDK", func(t *testing.T) {
		t.Setenv("JAVA_HOME", "")
		t.Setenv("PATH", t.TempDir())
		if JdkImage() != "" {
			t.Skip("the system has a default JDK")
		}
		var stdout, stderr bytes.Buffer
		code := Run(dir, Options{Format: FormatText, TypesOnly: true, Version: "test"}, &stdout, &stderr)
		if want := "no JDK found: kestrel check needs the JDK's classes to resolve types; set JAVA_HOME or pass --jdk-home DIR"; code != 2 || !strings.Contains(stderr.String(), want) {
			t.Fatalf("exit %d, stderr %q, want exit 2 and %q", code, stderr.String(), want)
		}
	})
}

// A model without compilations whose detekt tasks lint without type resolution needs no JDK.
func TestUntypedLintNeedsNoJdk(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/main/kotlin/com/example/A.kt")
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{map[string]any{"project": ":lib", "task": "detekt", "sources": []string{src}, "buildUponDefaultConfig": true}}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	for p, text := range map[string]string{src: "package com.example\n\nfun f(): Int = 1\n", filepath.Join(dir, "build/kestrel/model.json"): string(b)} {
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("JAVA_HOME", t.TempDir())
	var stdout, stderr bytes.Buffer
	if code := Run(dir, Options{Format: FormatText, Version: "test"}, &stdout, &stderr); code == 2 || strings.Contains(stderr.String(), "JDK") {
		t.Fatalf("exit %d, stderr %q: an untyped lint needs no JDK", code, stderr.String())
	}
}
