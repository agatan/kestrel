package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// Without a JDK every java.* reference would be a false error: ktrs check exits 2 before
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
	if err := os.MkdirAll(filepath.Join(dir, "build/ktrs"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/ktrs/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	notJdk := t.TempDir()
	for _, c := range []struct {
		name, javaHome, jdkHome, want string
	}{
		{"JAVA_HOME not a JDK", notJdk, "", "JAVA_HOME=" + notJdk + " is not a JDK"},
		{"--jdk-home not a JDK", "", notJdk, "--jdk-home " + notJdk + " is not a JDK"},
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
		if want := "no JDK found: ktrs check needs the JDK's classes to resolve types; set JAVA_HOME or pass --jdk-home DIR"; code != 2 || !strings.Contains(stderr.String(), want) {
			t.Fatalf("exit %d, stderr %q, want exit 2 and %q", code, stderr.String(), want)
		}
	})
}
