package cli

import (
	"bytes"
	"encoding/json"
	"encoding/xml"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/check"
	"github.com/agatan/kestrel/internal/harness"
)

func skipEnv(t *testing.T, missing string) {
	t.Helper()
	if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
		t.Fatalf("KESTREL_REQUIRE_ENV=1: %s", missing)
	}
	t.Skip(missing)
}

// kestrel check --format checkstyle on a project with a compiler warning: stdout is the
// checkstyle XML alone (reviewdog -f=checkstyle parses all of it), the warning is on stderr.
func TestCheckCheckstyleStdoutIsXMLAlone(t *testing.T) {
	if os.Getenv("JAVA_HOME") == "" {
		if home := "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"; fileExists(filepath.Join(home, "lib/modules")) {
			t.Setenv("JAVA_HOME", home)
		}
	}
	if check.JdkImage() == "" {
		skipEnv(t, "no JDK (JAVA_HOME)")
	}
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/com/example/Old.kt")
	if err := os.MkdirAll(filepath.Dir(src), 0o755); err != nil {
		t.Fatal(err)
	}
	code := "package com.example\n\n@Deprecated(\"use fresh\")\nfun old() = 1\n\nfun fresh() = old() + 42\n"
	if err := os.WriteFile(src, []byte(code), 0o644); err != nil {
		t.Fatal(err)
	}
	out := filepath.Join(dir, "lib/build/classes/kotlin/main")
	model := map[string]any{"rootDir": dir, "gradleVersion": "9",
		"compilations": []any{map[string]any{"project": ":lib", "projectDir": filepath.Join(dir, "lib"), "task": "compileKotlin", "sources": []string{src},
			"libraries": jars, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}}}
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

	var stdout, stderr bytes.Buffer
	exit := Run(Env{Args: []string{"check", dir, "--format", "checkstyle", "--builtin-rules", "style:MagicNumber"}, Stdout: &stdout, Stderr: &stderr})
	if exit != 1 {
		t.Fatalf("exit %d, want 1 (the MagicNumber finding)\n%s", exit, stderr.String())
	}
	got := stdout.String()
	if !strings.HasPrefix(got, "<?xml") || !strings.HasSuffix(got, "</checkstyle>\n") {
		t.Fatalf("stdout is not the checkstyle document alone:\n%s", got)
	}
	var report struct {
		XMLName xml.Name `xml:"checkstyle"`
		Files   []struct {
			Errors []struct {
				Source string `xml:"source,attr"`
			} `xml:"error"`
		} `xml:"file"`
	}
	if err := xml.Unmarshal(stdout.Bytes(), &report); err != nil {
		t.Fatalf("stdout is not checkstyle XML: %v\n%s", err, got)
	}
	if len(report.Files) != 1 || len(report.Files[0].Errors) != 1 || report.Files[0].Errors[0].Source != "detekt.MagicNumber" {
		t.Errorf("want the MagicNumber finding: %+v", report)
	}
	if !strings.Contains(stderr.String(), "deprecated") || !strings.Contains(stderr.String(), "Old.kt") {
		t.Errorf("the deprecation warning is not on stderr:\n%s", stderr.String())
	}
}
