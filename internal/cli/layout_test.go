package cli

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const printlnRuleJS = `export default {
  id: "NoPrintln",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (node.callee?.text === "println") ctx.report(node, "use the logger");
    },
  },
};
`

const layoutSource = `package com.example

fun f() {
    Thread.sleep(10)
    println("x")
}

fun answer() = 42
`

// The .kestrel/ files: rules.yml (its scripts resolved relative to .kestrel/), config.yml and
// baseline.json, each read without a flag and each preferred over the root file of earlier
// releases.
func TestLintReadsTheKestrelDirectory(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "src/A.kt")
	writeFiles(t, dir, map[string]string{
		".kestrel/rules.yml":        sleepRuleYAML + "scripts: ['rules/*.js']\n",
		".kestrel/rules/println.js": printlnRuleJS,
		"src/A.kt":                  layoutSource,
	})
	const sleep, println, builtin = "A.kt:4:5: use delay(10) [custom:NoSleep]", "A.kt:5:5: use the logger [custom:NoPrintln]", "[style:FunctionOnlyReturningConstant]"
	code, out, stderr := lintIn(dir, src)
	if code != 1 || !strings.Contains(out, sleep) || !strings.Contains(out, println) || strings.Contains(out, builtin) {
		t.Fatalf(".kestrel/rules.yml: exit %d\n%s\n%s", code, out, stderr)
	}

	// The legacy root files are ignored next to their .kestrel/ counterparts.
	writeFiles(t, dir, map[string]string{
		"kestrel-rules.yml":   "ruleSet: legacy\nrules:\n  - id: Legacy\n    message: legacy\n    match: { pattern: println($X) }\n",
		"kestrel.yml":         "builtinRules: maybe\n",
		".kestrel/config.yml": "failOnStaleBaseline: false\n",
	})
	if code, out, stderr := lintIn(dir, src); code != 1 || strings.Contains(out, "legacy") || strings.Contains(out, builtin) {
		t.Fatalf("legacy files next to .kestrel/: exit %d\n%s\n%s", code, out, stderr)
	}
	writeFiles(t, dir, map[string]string{".kestrel/config.yml": "builtinRules: [style]\n"})
	if code, out, stderr := lintIn(dir, src); code != 1 || !strings.Contains(out, builtin) {
		t.Fatalf(".kestrel/config.yml: exit %d\n%s\n%s", code, out, stderr)
	}

	// .kestrel/baseline.json is the baseline without --baseline, with failOnStaleBaseline too.
	baseline := filepath.Join(dir, ".kestrel/baseline.json")
	if code, _, stderr := lintIn(dir, "--write-baseline", baseline, src); code != 0 || !strings.Contains(stderr, "wrote baseline "+baseline) {
		t.Fatalf("--write-baseline: exit %d\n%s", code, stderr)
	}
	writeFiles(t, dir, map[string]string{".kestrel/config.yml": "builtinRules: [style]\nfailOnStaleBaseline: true\n"})
	if code, out, stderr := lintIn(dir, src); code != 0 || out != "" {
		t.Fatalf("default baseline: exit %d\n%s\n%s", code, out, stderr)
	}
	writeFiles(t, dir, map[string]string{"src/A.kt": strings.Replace(layoutSource, "    println(\"x\")\n", "", 1)})
	if code, _, stderr := lintIn(dir, src); code != 1 || !strings.Contains(stderr, `stale baseline entry: "custom:NoPrintln"`) {
		t.Fatalf("stale entry of the default baseline: exit %d\n%s", code, stderr)
	}
	// --baseline replaces it.
	other := filepath.Join(dir, "other.json")
	if err := os.WriteFile(other, []byte(`{"kestrelBaseline":1,"issues":[]}`), 0o644); err != nil {
		t.Fatal(err)
	}
	if code, out, stderr := lintIn(dir, "--baseline", other, src); code != 1 || !strings.Contains(out, sleep) {
		t.Fatalf("--baseline over the default: exit %d\n%s\n%s", code, out, stderr)
	}
}

// Without .kestrel/ the root files of earlier releases still configure the lint.
func TestLintReadsTheLegacyRootFiles(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "src/A.kt")
	writeFiles(t, dir, map[string]string{
		"kestrel-rules.yml": sleepRuleYAML,
		"kestrel.yml":       "builtinRules: [style]\n",
		"src/A.kt":          layoutSource,
	})
	code, out, stderr := lintIn(dir, src)
	if code != 1 || !strings.Contains(out, "[custom:NoSleep]") || !strings.Contains(out, "[style:FunctionOnlyReturningConstant]") {
		t.Fatalf("exit %d\n%s\n%s", code, out, stderr)
	}
}
