package cli

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const sleepRuleYAML = `ruleSet: custom
rules:
  - id: NoSleep
    message: "use delay($MS)"
    match: { pattern: Thread.sleep($MS) }
`

// lintIn runs `kestrel lint --base dir args...`.
func lintIn(dir string, args ...string) (int, string, string) {
	var out, errOut bytes.Buffer
	code := Run(Env{Args: append([]string{"lint", "--base", dir}, args...), Stdout: &out, Stderr: &errOut})
	return code, out.String(), errOut.String()
}

// The built-in rules are off unless selected: kestrel lint runs the custom rules only, the detekt
// config still configures them, and --builtin-rules / builtinRules of kestrel.yml opt in.
func TestLintRunsOnlyCustomRulesUnlessBuiltinRulesAreSelected(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "src/A.kt")
	writeFiles(t, dir, map[string]string{
		"kestrel-rules.yml": sleepRuleYAML,
		"src/A.kt": `package com.example

fun f() {
    Thread.sleep(10)
}

fun answer() = 42
`,
	})
	const custom, builtin = "A.kt:4:5: use delay(10) [custom:NoSleep]", "[style:FunctionOnlyReturningConstant]"
	code, out, stderr := lintIn(dir, src)
	if code != 1 || !strings.Contains(out, custom) || strings.Count(out, "\n") != 1 {
		t.Fatalf("default: exit %d\n%s\n%s", code, out, stderr)
	}
	for _, sel := range []string{"all", "detekt", "style", "style:FunctionOnlyReturningConstant", "potential-bugs,style"} {
		if code, out, stderr := lintIn(dir, "--builtin-rules", sel, src); code != 1 || !strings.Contains(out, custom) || !strings.Contains(out, builtin) {
			t.Errorf("--builtin-rules %s: exit %d\n%s\n%s", sel, code, out, stderr)
		}
	}
	if code, out, _ := lintIn(dir, "--builtin-rules", "ktlint", src); code != 1 || strings.Contains(out, builtin) {
		t.Errorf("--builtin-rules ktlint ran a detekt rule: exit %d\n%s", code, out)
	}
	if code, _, stderr := lintIn(dir, "--builtin-rules", "style:NoSuchRule", src); code != 2 || !strings.Contains(stderr, "style:NoSuchRule") {
		t.Errorf("unknown rule: exit %d\n%s", code, stderr)
	}
	// kestrel.yml opts in; --custom-only overrides it.
	writeFiles(t, dir, map[string]string{"kestrel.yml": "builtinRules: [style]\n"})
	if code, out, stderr := lintIn(dir, src); code != 1 || !strings.Contains(out, builtin) {
		t.Errorf("builtinRules of kestrel.yml: exit %d\n%s\n%s", code, out, stderr)
	}
	if code, out, stderr := lintIn(dir, "--custom-only", src); code != 1 || strings.Contains(out, builtin) || !strings.Contains(out, custom) {
		t.Errorf("--custom-only: exit %d\n%s\n%s", code, out, stderr)
	}
	writeFiles(t, dir, map[string]string{"kestrel.yml": "builtinRules: maybe\n"})
	if code, _, stderr := lintIn(dir, src); code != 2 || !strings.Contains(stderr, `"maybe"`) {
		t.Errorf("bad builtinRules: exit %d\n%s", code, stderr)
	}
	if err := os.Remove(filepath.Join(dir, "kestrel.yml")); err != nil {
		t.Fatal(err)
	}
	// The detekt config configures the custom rules with the built-in rules off.
	cfg := filepath.Join(dir, "detekt.yml")
	writeFiles(t, dir, map[string]string{"detekt.yml": "custom:\n  NoSleep:\n    excludes: ['**/A.kt']\n"})
	if code, out, stderr := lintIn(dir, "--config", cfg, src); code != 0 || out != "" {
		t.Errorf("excluded by the config: exit %d\n%s\n%s", code, out, stderr)
	}
	writeFiles(t, dir, map[string]string{"detekt.yml": "custom:\n  NoSleep:\n    active: false\n"})
	if code, _, stderr := lintIn(dir, "--config", cfg, src); code != 2 || !strings.Contains(stderr, "no rule to run") {
		t.Errorf("no active rule: exit %d\n%s", code, stderr)
	}
}

// --write-baseline snapshots the findings (kestrel's format, line independent): read back they
// suppress everything, and --fail-on-stale-baseline reports each entry no finding used.
func TestLintWriteBaselineAndStaleEntries(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "src/A.kt")
	const code0 = `package com.example

fun f() {
    Thread.sleep(10)
    Thread.sleep(10)
}

fun g() {
    Thread.sleep(20)
}
`
	writeFiles(t, dir, map[string]string{"kestrel-rules.yml": sleepRuleYAML, "src/A.kt": code0})
	baseline := filepath.Join(dir, "kestrel-baseline.json")
	if code, out, stderr := lintIn(dir, "--write-baseline", baseline, src); code != 0 || out != "" || !strings.Contains(stderr, "wrote baseline "+baseline+" with 3 findings") {
		t.Fatalf("--write-baseline: exit %d\n%s\n%s", code, out, stderr)
	}
	text, err := os.ReadFile(baseline)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(text), `"file":"src/A.kt"`) || !strings.Contains(string(text), `"count":2`) || strings.Count(string(text), `"rule":"custom:NoSleep"`) != 2 {
		t.Fatalf("baseline:\n%s", text)
	}
	check := func(wantCode int, wantStale ...string) {
		t.Helper()
		code, out, stderr := lintIn(dir, "--baseline", baseline, "--fail-on-stale-baseline", src)
		if code != wantCode || out != "" || strings.Count(stderr, "stale baseline entry:") != len(wantStale) {
			t.Fatalf("exit %d (want %d)\n%s\n%s", code, wantCode, out, stderr)
		}
		for _, s := range wantStale {
			if !strings.Contains(stderr, "error: stale baseline entry: "+s) {
				t.Errorf("no stale entry %s:\n%s", s, stderr)
			}
		}
	}
	check(0)
	// Lines above the findings do not change their entries.
	writeFiles(t, dir, map[string]string{"src/A.kt": "// a comment\n\n" + code0})
	check(0)
	// One of the two findings in f fixed: one stale entry of f.
	writeFiles(t, dir, map[string]string{"src/A.kt": strings.Replace(code0, "    Thread.sleep(10)\n", "", 1)})
	check(1, `"custom:NoSleep" "src/A.kt" "Thread.sleep(10)"`)
	// Without --fail-on-stale-baseline the run passes.
	if code, out, stderr := lintIn(dir, "--baseline", baseline, src); code != 0 || out != "" || strings.Contains(stderr, "stale") {
		t.Errorf("without --fail-on-stale-baseline: exit %d\n%s\n%s", code, out, stderr)
	}
	// Everything fixed: all three entries are stale.
	writeFiles(t, dir, map[string]string{"src/A.kt": "package com.example\n"})
	check(1, `"custom:NoSleep" "src/A.kt" "Thread.sleep(10)"`, `"custom:NoSleep" "src/A.kt" "Thread.sleep(10)"`, `"custom:NoSleep" "src/A.kt" "Thread.sleep(20)"`)
	// A new finding is reported next to a stale entry.
	writeFiles(t, dir, map[string]string{"src/A.kt": strings.Replace(code0, "Thread.sleep(20)", "Thread.sleep(30)", 1)})
	if code, out, stderr := lintIn(dir, "--baseline", baseline, "--fail-on-stale-baseline", src); code != 1 || !strings.Contains(out, "A.kt:9:5: use delay(30)") ||
		strings.Count(stderr, "stale baseline entry:") != 1 || !strings.Contains(stderr, `"Thread.sleep(20)"`) {
		t.Errorf("new finding and stale entry: exit %d\n%s\n%s", code, out, stderr)
	}
}

func TestLintFailOnStaleBaselineNeedsABaseline(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	writeFiles(t, dir, map[string]string{"kestrel-rules.yml": sleepRuleYAML, "A.kt": "package com.example\n"})
	if code, _, stderr := lintIn(dir, "--fail-on-stale-baseline", src); code != 2 || !strings.Contains(stderr, "needs --baseline") {
		t.Errorf("without --baseline: exit %d\n%s", code, stderr)
	}
	if code, _, stderr := lintIn(dir, "--fail-on-stale-baseline", "--baseline", filepath.Join(dir, "missing.json"), src); code != 2 || !strings.Contains(stderr, "does not exist") {
		t.Errorf("missing baseline: exit %d\n%s", code, stderr)
	}
	writeFiles(t, dir, map[string]string{"kestrel.yml": "failOnStaleBaseline: true\n"})
	if code, _, stderr := lintIn(dir, src); code != 2 || !strings.Contains(stderr, "needs --baseline") {
		t.Errorf("failOnStaleBaseline of kestrel.yml without --baseline: exit %d\n%s", code, stderr)
	}
}

// A .xml path writes detekt's format, which round-trips the same way.
func TestLintWriteDetektBaseline(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	writeFiles(t, dir, map[string]string{"kestrel-rules.yml": sleepRuleYAML, "A.kt": "package com.example\n\nfun f() {\n    Thread.sleep(10)\n}\n"})
	baseline := filepath.Join(dir, "baseline.xml")
	if code, out, stderr := lintIn(dir, "--write-baseline", baseline, src); code != 0 || out != "" {
		t.Fatalf("--write-baseline: exit %d\n%s\n%s", code, out, stderr)
	}
	if text, _ := os.ReadFile(baseline); !strings.HasPrefix(string(text), "<?xml") || !strings.Contains(string(text), "<ID>NoSleep:A.kt:") {
		t.Fatalf("baseline:\n%s", text)
	}
	if code, out, stderr := lintIn(dir, "--baseline", baseline, "--fail-on-stale-baseline", src); code != 0 || out != "" {
		t.Errorf("reload: exit %d\n%s\n%s", code, out, stderr)
	}
}

// Two-phase findings round-trip through a written baseline; once the duplicate is gone its
// entry is stale.
func TestLintTwoPhaseBaselineRoundTrip(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{
		"module-a/src/main/kotlin/com/example/a/Users.kt":     "package com.example.a\n\nobject Users : Table(\"users\")\n",
		"module-b/src/test/kotlin/com/example/b/FakeUsers.kt": "package com.example.b\n\nobject FakeUsers : Table(\"users\")\n",
		"rules/duplicateTableName.js":                         duplicateTableNameJS,
	})
	base, err := canonicalize(dir)
	if err != nil {
		t.Fatal(err)
	}
	rules := filepath.Join(base, "rules/duplicateTableName.js")
	baseline := filepath.Join(base, "kestrel-baseline.json")
	run := func(extra ...string) (int, string, string) {
		return lintIn(base, append(append([]string{"--rules", rules}, extra...), filepath.Join(base, "module-a"), filepath.Join(base, "module-b"))...)
	}
	if code, out, stderr := run("--write-baseline", baseline); code != 0 || out != "" || !strings.Contains(stderr, "with 1 findings") {
		t.Fatalf("--write-baseline: exit %d\n%s\n%s", code, out, stderr)
	}
	if text, _ := os.ReadFile(baseline); !strings.Contains(string(text), `"file":"module-b/src/test/kotlin/com/example/b/FakeUsers.kt","signature":"FakeUsers : Table"}`) {
		t.Errorf("baseline:\n%s", text)
	}
	if code, out, stderr := run("--baseline", baseline, "--fail-on-stale-baseline"); code != 0 || out != "" {
		t.Errorf("reload: exit %d\n%s\n%s", code, out, stderr)
	}
	writeFiles(t, base, map[string]string{"module-b/src/test/kotlin/com/example/b/FakeUsers.kt": "package com.example.b\n\nobject FakeUsers : Table(\"fake_users\")\n"})
	if code, out, stderr := run("--baseline", baseline, "--fail-on-stale-baseline"); code != 1 || out != "" || !strings.Contains(stderr, `stale baseline entry: "custom:DuplicateTableName" "module-b/src/test/kotlin/com/example/b/FakeUsers.kt"`) {
		t.Errorf("duplicate removed: exit %d\n%s\n%s", code, out, stderr)
	}
}

// --auto-correct fixes a baselined finding: its entry is stale in the same run, and a baseline
// written by that run leaves it out.
func TestLintAutoCorrectMakesBaselineEntriesStale(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	writeFiles(t, dir, map[string]string{"kestrel-rules.yml": fixRulesYAML, "rule.js": fixRuleJS, "A.kt": "package com.example.app\n\nsuspend fun f() {\n    Thread.sleep(10)\n}\n"})
	baseline := filepath.Join(dir, "kestrel-baseline.json")
	if code, _, stderr := lintIn(dir, "--write-baseline", baseline, src); code != 0 {
		t.Fatalf("--write-baseline: exit %d\n%s", code, stderr)
	}
	code, out, stderr := lintIn(dir, "--baseline", baseline, "--fail-on-stale-baseline", "--auto-correct", src)
	fixed, _ := os.ReadFile(src)
	if code != 1 || !strings.Contains(string(fixed), "delay(10)") || !strings.Contains(stderr, `stale baseline entry: "custom:NoSleep" "A.kt"`) {
		t.Errorf("--auto-correct: exit %d\n%s\n%s\n%s", code, out, stderr, fixed)
	}
	writeFiles(t, dir, map[string]string{"A.kt": "package com.example.app\n\nsuspend fun f() {\n    Thread.sleep(10)\n}\n"})
	if code, _, stderr := lintIn(dir, "--write-baseline", baseline, "--auto-correct", src); code != 0 || !strings.Contains(stderr, "with 0 findings") {
		t.Errorf("--write-baseline --auto-correct: exit %d\n%s", code, stderr)
	}
}

// An empty --builtin-rules value is an error in both spellings; --write-baseline with
// --fail-on-stale-baseline is rejected, while failOnStaleBaseline of kestrel.yml does not stop
// writing a baseline.
func TestBuiltinRulesAndBaselineOptionErrors(t *testing.T) {
	dir := t.TempDir()
	for _, args := range [][]string{{"check", dir, "--builtin-rules", ""}, {"check", dir, "--builtin-rules="}, {"lint", "--base", dir, "--builtin-rules", ""}} {
		var out, errOut bytes.Buffer
		if code := Run(Env{Args: args, Stdout: &out, Stderr: &errOut}); code != 2 {
			t.Errorf("%q: exit %d\n%s", args, code, errOut.String())
		}
	}
	src := filepath.Join(dir, "A.kt")
	writeFiles(t, dir, map[string]string{"kestrel-rules.yml": sleepRuleYAML, "A.kt": "package com.example\n\nfun f() {\n    Thread.sleep(10)\n}\n"})
	baseline := filepath.Join(dir, "b.json")
	if code, _, stderr := lintIn(dir, "--write-baseline", baseline, "--fail-on-stale-baseline", src); code != 2 || !strings.Contains(stderr, "cannot be combined") {
		t.Errorf("both flags: exit %d\n%s", code, stderr)
	}
	writeFiles(t, dir, map[string]string{"kestrel.yml": "failOnStaleBaseline: true\n"})
	if code, _, stderr := lintIn(dir, "--write-baseline", baseline, src); code != 0 {
		t.Errorf("--write-baseline with failOnStaleBaseline of kestrel.yml: exit %d\n%s", code, stderr)
	}
	if code, _, stderr := lintIn(dir, "--baseline", baseline, src); code != 0 || strings.Contains(stderr, "stale") {
		t.Errorf("reload: exit %d\n%s", code, stderr)
	}
}
