package cli

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func run(args ...string) (int, string, string) {
	var out, errOut bytes.Buffer
	code := Run(Env{Args: args, Stdout: &out, Stderr: &errOut})
	return code, out.String(), errOut.String()
}

const migrateDetektYAML = `build:
  maxIssues: 0
config:
  validation: true
console-reports:
  active: true
output-reports:
  active: true
comments:
  active: false
style:
  MaxLineLength:
    maxLineLength: 140
  ForbiddenComment:
    comments:
      - reason: 'FIXME: fix it before merging'
        value: 'FIXME:'
    allowedPatterns: '(?i)^\s*(?!TODO\(#\d+\))TODO:'
  NoSuchRule:
    active: true
ktlint:
  active: false
example-plugin:
  NoFoo:
    active: true
    pattern: 'foo\d+'
`

// A long line (150 columns) over the migrated maxLineLength, and one (130) under it.
var migrateSource = "package com.example\n\n// FIXME: remove\n// TODO(#12): allowed by the pattern\nfun f() {\n    (1..3).forEach { println(it) }\n}\n\nval long = \"" +
	strings.Repeat("x", 150-13) + "\"\nval short = \"" + strings.Repeat("x", 130-14) + "\"\n"

// kestrel migrate-detekt writes a .kestrel/config.yml that kestrel lint runs with as the detekt
// config did: no --config, detektVersion's dialect, the rules' options; what it cannot carry over
// is reported, and an existing file is kept unless --force.
func TestMigrateDetekt(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{"config/detekt.yml": migrateDetektYAML, "src/A.kt": migrateSource,
		"build/generated/ksp/main/kotlin/G.kt": migrateSource, "app/build/generated/ksp/main/kotlin/H.kt": migrateSource})
	from, out := filepath.Join(dir, "config/detekt.yml"), filepath.Join(dir, ".kestrel/config.yml")
	args := []string{"migrate-detekt", "--from", from, "--detekt-version", "2.0.0-alpha.7", "--out", out}

	code, printed, stderr := run(append(args, "--dry-run")...)
	if code != 0 || fileExists(out) {
		t.Fatalf("--dry-run: exit %d, wrote %v\n%s", code, fileExists(out), stderr)
	}
	for _, want := range []string{
		"builtinRules:\n  - detekt-2.0-alpha.7\n", "comments:\n  active: false\n", "    maxLineLength: 140\n",
		`    allowedPatterns: '(?i)^\s*(?!TODO\(#\d+\))TODO:'` + "\n", "# example-plugin:\n#   NoFoo:\n",
	} {
		if !strings.Contains(printed, want) {
			t.Errorf("config lacks %q:\n%s", want, printed)
		}
	}
	for _, gone := range []string{"detektVersion", "NoSuchRule", "console-reports", "maxIssues", "  - comments", "ktlint\n"} {
		if strings.Contains(printed, gone) {
			t.Errorf("config has %q:\n%s", gone, printed)
		}
	}
	for _, want := range []string{
		"left out detekt-only sections (detekt's run, not rules): build, config, console-reports, output-reports",
		"rule sets of detekt plugins are not built into kestrel", "  example-plugin: NoFoo\n",
		"are left out: style:NoSuchRule", "kestrel check --write-baseline .kestrel/baseline.json",
	} {
		if !strings.Contains(stderr, want) {
			t.Errorf("report lacks %q:\n%s", want, stderr)
		}
	}

	if code, _, stderr := run(args...); code != 0 || !strings.Contains(stderr, "wrote "+out) {
		t.Fatalf("write: exit %d\n%s", code, stderr)
	}
	if written, err := os.ReadFile(out); err != nil || string(written) != printed {
		t.Fatalf("written config differs from --dry-run (%v):\n%s", err, written)
	}
	writeFiles(t, dir, map[string]string{".kestrel/config.yml": "# edited\n" + printed})
	if code, _, stderr := run(args...); code != 2 || !strings.Contains(stderr, "pass --force") {
		t.Fatalf("overwrite without --force: exit %d\n%s", code, stderr)
	}
	if written, _ := os.ReadFile(out); !strings.HasPrefix(string(written), "# edited\n") {
		t.Fatal("the existing config was overwritten without --force")
	}
	if code, _, stderr := run(append(args, "--force")...); code != 0 {
		t.Fatalf("--force: exit %d\n%s", code, stderr)
	}

	src := filepath.Join(dir, "src/A.kt")
	code, report, stderr := lintIn(dir, src, filepath.Join(dir, "build/generated/ksp/main/kotlin/G.kt"), filepath.Join(dir, "app/build/generated/ksp/main/kotlin/H.kt"))
	for _, want := range []string{
		"A.kt:3:1: FIXME: fix it before merging [style:ForbiddenComment]",
		"A.kt:9:1: Line detected, which is longer than the defined maximum line length in the code style. [style:MaxLineLength]",
		"[standard-library:ForEachOnRange]",
	} {
		if !strings.Contains(report, want) {
			t.Errorf("kestrel lint lacks %q: exit %d\n%s\n%s", want, code, report, stderr)
		}
	}
	for _, gone := range []string{"A.kt:4:", "A.kt:10:1", "[ktlint:", "[comments:", "G.kt", "H.kt"} {
		if strings.Contains(report, gone) {
			t.Errorf("kestrel lint reports %q:\n%s", gone, report)
		}
	}
	if code != 1 || strings.Contains(stderr, "warning") {
		t.Errorf("kestrel lint: exit %d\n%s", code, stderr)
	}
	baseline := filepath.Join(dir, ".kestrel/baseline.json")
	if code, _, stderr := lintIn(dir, "--write-baseline", baseline, src); code != 0 {
		t.Fatalf("--write-baseline: exit %d\n%s", code, stderr)
	}
	if code, report, stderr := lintIn(dir, "--fail-on-stale-baseline", src); code != 0 || report != "" {
		t.Fatalf("with the baseline: exit %d\n%s\n%s", code, report, stderr)
	}
}

// A rule set of .kestrel/rules.yml is the configuration of custom rules: carried over, and
// kestrel lint applies it.
func TestMigrateDetektKeepsCustomRuleSets(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{
		".kestrel/rules.yml": sleepRuleYAML,
		"detekt.yml":         "custom:\n  NoSleep:\n    excludes: ['**/A.kt']\n",
		"src/A.kt":           "package com.example\n\nfun f() {\n    Thread.sleep(10)\n}\n",
		"src/B.kt":           "package com.example\n\nfun g() {\n    Thread.sleep(10)\n}\n",
	})
	out := filepath.Join(dir, ".kestrel/config.yml")
	if code, _, stderr := run("migrate-detekt", "--from", filepath.Join(dir, "detekt.yml"), "--out", out); code != 0 || strings.Contains(stderr, "warning") {
		t.Fatalf("migrate: exit %d\n%s", code, stderr)
	}
	if code, report, stderr := lintIn(dir, filepath.Join(dir, "src")); code != 1 || strings.Contains(report, "A.kt:4:5: use delay") || !strings.Contains(report, "B.kt:4:5: use delay(10) [custom:NoSleep]") {
		t.Fatalf("lint: exit %d\n%s\n%s", code, report, stderr)
	}
}

func TestMigrateDetektErrors(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{"detekt.yml": "style: [\n", "ok.yml": "style:\n  active: true\n"})
	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"migrate-detekt"}, "--from detekt.yml is required"},
		{[]string{"migrate-detekt", "--from", filepath.Join(dir, "missing.yml"), "--dry-run"}, "missing.yml"},
		{[]string{"migrate-detekt", "--from", filepath.Join(dir, "detekt.yml"), "--dry-run"}, "detekt.yml"},
		{[]string{"migrate-detekt", "--from", filepath.Join(dir, "ok.yml"), "--detekt-version", "3.0", "--dry-run"}, `detekt version "3.0"`},
		{[]string{"migrate-detekt", "--from", filepath.Join(dir, "ok.yml"), "--bogus"}, "usage:"},
	} {
		if code, _, stderr := run(tc.args...); code != 2 || !strings.Contains(stderr, tc.want) {
			t.Errorf("%v: exit %d\n%s", tc.args, code, stderr)
		}
	}
}

// --out is a regular file or nothing: a directory or a symbolic link is never written through,
// with or without --force; --force replaces a file by renaming a complete one over it.
func TestMigrateDetektOutput(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{"config/detekt.yml": "style:\n  active: true\n", "target.yml": "kept\n"})
	from := filepath.Join(dir, "config/detekt.yml")
	if err := os.Mkdir(filepath.Join(dir, "adir"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(dir, "target.yml"), filepath.Join(dir, "link.yml")); err != nil {
		t.Fatal(err)
	}
	for _, out := range []string{"adir", "link.yml"} {
		for _, force := range []bool{false, true} {
			args := []string{"migrate-detekt", "--from", from, "--out", filepath.Join(dir, out)}
			if force {
				args = append(args, "--force")
			}
			if code, _, stderr := run(args...); code != 2 || !strings.Contains(stderr, "is not a regular file") {
				t.Errorf("%s force=%v: exit %d\n%s", out, force, code, stderr)
			}
		}
	}
	if text, _ := os.ReadFile(filepath.Join(dir, "target.yml")); string(text) != "kept\n" {
		t.Fatalf("written through the symbolic link: %q", text)
	}
	out := filepath.Join(dir, ".kestrel/config.yml")
	writeFiles(t, dir, map[string]string{".kestrel/config.yml": "old\n"})
	if code, _, stderr := run("migrate-detekt", "--from", from, "--out", out, "--force"); code != 0 {
		t.Fatalf("--force: exit %d\n%s", code, stderr)
	}
	text, err := os.ReadFile(out)
	if err != nil {
		t.Fatal(err)
	}
	// The header names the source relative to the project, not by its absolute path.
	if !strings.HasPrefix(string(text), "# kestrel configuration, generated by `kestrel migrate-detekt` from config/detekt.yml.\n") || strings.Contains(string(text), dir) {
		t.Errorf("header:\n%s", text)
	}
	entries, err := os.ReadDir(filepath.Dir(out))
	if err != nil || len(entries) != 1 {
		t.Errorf("temporary files left: %v %v", entries, err)
	}
}

func TestLintRejectsUnknownDetektVersion(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{"A.kt": "package com.example\n"})
	if code, _, stderr := lintIn(dir, "--builtin-rules", "all", "--detekt-version", "latest", filepath.Join(dir, "A.kt")); code != 2 || !strings.Contains(stderr, `--detekt-version: detekt version "latest"`) {
		t.Errorf("exit %d\n%s", code, stderr)
	}
}
