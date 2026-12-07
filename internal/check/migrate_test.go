package check

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/lint"
)

// A .kestrel/config.yml migrated from a detekt 2.0.0-alpha.7 config configures kestrel check
// without detekt tasks or detekt.yml: the alpha.7 dialect (detektVersion), the rules' options
// and regexes; the plugin rule set left as comments is not read.
func TestCheckRunsAMigratedDetektConfig(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	detekt, err := lint.ParseYAML(`comments:
  active: false
style:
  MaxLineLength:
    maxLineLength: 60
  ForbiddenComment:
    comments:
      - reason: 'FIXME: fix it before merging'
        value: 'FIXME:'
    allowedPatterns: '(?i)^\s*(?!TODO\(#\d+\))TODO:'
example-plugin:
  NoFoo:
    pattern: 'foo\d+'
`)
	if err != nil {
		t.Fatal(err)
	}
	m, err := lint.MigrateDetekt([]*lint.YAML{detekt}, "2.0.0-alpha.7", nil)
	if err != nil {
		t.Fatal(err)
	}
	config, err := m.Render(nil)
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/Lib.kt")
	writeTree(t, dir, map[string]string{
		".kestrel/config.yml": config,
		"lib/src/Lib.kt": "package com.example\n\n// FIXME: remove\n// TODO(#12): allowed by the pattern\nfun f() {\n" +
			"    (1..3).forEach { println(it) }\n}\n\nval long = \"" + strings.Repeat("x", 61-13) + "\"\n",
	})
	out := filepath.Join(dir, "lib/build/classes/kotlin/main")
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "detektOmitted": true,
		"compilations": []any{map[string]any{"project": ":lib", "projectDir": filepath.Join(dir, "lib"), "task": "compileKotlin",
			"sources": []string{src}, "libraries": jars, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}},
	})
	code, stdout, stderr := checkIn(dir, Options{Format: FormatText})
	for _, want := range []string{
		"Lib.kt:3:1: FIXME: fix it before merging [style:ForbiddenComment]",
		"Lib.kt:9:1: Line detected, which is longer than the defined maximum line length in the code style. [style:MaxLineLength]",
		"[standard-library:ForEachOnRange]",
	} {
		if !strings.Contains(stdout, want) {
			t.Errorf("lacks %q: exit %d\n%s\n%s", want, code, stdout, stderr)
		}
	}
	if code != 1 || strings.Contains(stdout, "Lib.kt:4:") || strings.Contains(stdout, "[comments:") || strings.Contains(stderr, "warning") {
		t.Fatalf("exit %d\n%s\n%s", code, stdout, stderr)
	}
	baseline := filepath.Join(dir, ".kestrel/baseline.json")
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, WriteBaseline: baseline}); code != 0 {
		t.Fatalf("--write-baseline: exit %d\n%s", code, stderr)
	}
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true}); code != 0 || stdout != "" {
		t.Fatalf("with the baseline: exit %d\n%s\n%s", code, stdout, stderr)
	}
}
