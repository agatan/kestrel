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
	writeFiles(t, dir, map[string]string{"config/detekt.yml": migrateDetektYAML, "src/A.kt": migrateSource})
	from, out := filepath.Join(dir, "config/detekt.yml"), filepath.Join(dir, ".kestrel/config.yml")
	args := []string{"migrate-detekt", "--from", from, "--detekt-version", "2.0.0-alpha.7", "--out", out}

	code, printed, stderr := run(append(args, "--dry-run")...)
	if code != 0 || fileExists(out) {
		t.Fatalf("--dry-run: exit %d, wrote %v\n%s", code, fileExists(out), stderr)
	}
	for _, want := range []string{
		"detektVersion: '2.0.0-alpha.7'\n", "builtinRules:\n  - complexity\n", "    maxLineLength: 140\n",
		`    allowedPatterns: '(?i)^\s*(?!TODO\(#\d+\))TODO:'` + "\n", "# example-plugin:\n#   NoFoo:\n",
	} {
		if !strings.Contains(printed, want) {
			t.Errorf("config lacks %q:\n%s", want, printed)
		}
	}
	for _, gone := range []string{"NoSuchRule", "console-reports", "maxIssues", "  - comments", "ktlint\n"} {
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
	code, report, stderr := lintIn(dir, src)
	for _, want := range []string{
		"A.kt:3:1: FIXME: fix it before merging [style:ForbiddenComment]",
		"A.kt:9:1: Line detected, which is longer than the defined maximum line length in the code style. [style:MaxLineLength]",
		"[standard-library:ForEachOnRange]",
	} {
		if !strings.Contains(report, want) {
			t.Errorf("kestrel lint lacks %q: exit %d\n%s\n%s", want, code, report, stderr)
		}
	}
	for _, gone := range []string{"A.kt:4:", "A.kt:10:1", "[ktlint:", "[comments:"} {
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
