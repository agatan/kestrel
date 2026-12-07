package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/lint"
)

func writeTree(t *testing.T, dir string, files map[string]string) {
	t.Helper()
	for name, text := range files {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

func writeModel(t *testing.T, dir string, model map[string]any) {
	t.Helper()
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	writeTree(t, dir, map[string]string{"build/kestrel/model.json": string(b)})
}

// checkIn runs kestrel check on dir: the exit code, stdout and stderr.
func checkIn(dir string, o Options) (int, string, string) {
	var out, errOut bytes.Buffer
	o.Version = "test"
	code := Run(dir, o, &out, &errOut)
	return code, out.String(), errOut.String()
}

const typedNoPrintlnJS = `export default {
  id: "NoPrintln",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (ctx.semantic.call(node)?.fqName === "kotlin.io.println") ctx.report(node, "use the logger");
    },
  },
};
`

// A model without detekt tasks and without detekt.yml: kestrel check runs the custom rules (a typed
// one too, with type resolution) over the compilations' sources and no built-in rule; a written
// baseline round-trips, and fixing a finding makes its entry stale.
func TestCheckCustomRulesWithoutDetektTasks(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/Lib.kt")
	const code0 = `package com.example

fun greet(name: String) {
    println("hi " + name)
}

fun println(x: Int) = x

fun answer() = println(42)
`
	writeTree(t, dir, map[string]string{
		"lib/src/Lib.kt":    code0,
		"kestrel-rules.yml": "ruleSet: project\nscripts: ['noPrintln.js']\n",
		"noPrintln.js":      typedNoPrintlnJS,
		"kestrel.yml":       "failOnStaleBaseline: false\n",
		"lib/src/Other.kt":  "package com.example\n\nfun other() = 1\n",
	})
	out := filepath.Join(dir, "lib/build/classes/kotlin/main")
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9",
		"compilations": []any{map[string]any{"project": ":lib", "projectDir": filepath.Join(dir, "lib"), "task": "compileKotlin",
			"sources": []string{src, filepath.Join(dir, "lib/src/Other.kt")}, "libraries": jars, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}},
	})
	// Type resolution tells kotlin.io.println from the local println: one finding, and no
	// built-in finding (FunctionOnlyReturningConstant, ...).
	code, stdout, stderr := checkIn(dir, Options{Format: FormatText})
	if code != 1 || !strings.Contains(stdout, "Lib.kt:4:5: use the logger [project:NoPrintln]") || strings.Count(stdout, "NoPrintln") != 1 || strings.Contains(stdout, "[style:") {
		t.Fatalf("custom rules: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if !strings.Contains(stderr, "files linted with type resolution") {
		t.Errorf("not linted with type resolution:\n%s", stderr)
	}
	// Opting in runs the built-in rules on the compilations as well.
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, BuiltinRules: &lint.AllBuiltinRules}); code != 1 || !strings.Contains(stdout, "[project:NoPrintln]") || !strings.Contains(stdout, "[style:") {
		t.Errorf("--builtin-rules all: exit %d\n%s\n%s", code, stdout, stderr)
	}
	baseline := filepath.Join(dir, "kestrel-baseline.json")
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, WriteBaseline: baseline}); code != 0 || strings.Contains(stdout, "NoPrintln") || !strings.Contains(stderr, "with 1 findings") {
		t.Fatalf("--write-baseline: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if text, _ := os.ReadFile(baseline); !strings.Contains(string(text), `"rule":"project:NoPrintln","file":"lib/src/Lib.kt"`) {
		t.Fatalf("baseline:\n%s", text)
	}
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, Baseline: baseline, FailOnStaleBaseline: true}); code != 0 || strings.Contains(stdout, "NoPrintln") {
		t.Errorf("reload: exit %d\n%s\n%s", code, stdout, stderr)
	}
	// kestrel.yml can ask for the stale check; fixing the finding makes its entry stale.
	writeTree(t, dir, map[string]string{"kestrel.yml": "failOnStaleBaseline: true\n", "lib/src/Lib.kt": strings.Replace(code0, `println("hi " + name)`, `print("hi " + name)`, 1)})
	code, stdout, stderr = checkIn(dir, Options{Format: FormatJSON, Baseline: baseline})
	var doc struct {
		ExitCode      int `json:"exitCode"`
		StaleBaseline []struct {
			Baseline, Entry string
		} `json:"staleBaseline"`
	}
	if err := json.Unmarshal([]byte(stdout), &doc); err != nil {
		t.Fatalf("%v\n%s", err, stdout)
	}
	if code != 1 || doc.ExitCode != 1 || len(doc.StaleBaseline) != 1 || doc.StaleBaseline[0].Baseline != baseline || !strings.HasPrefix(doc.StaleBaseline[0].Entry, `"project:NoPrintln" "lib/src/Lib.kt"`) ||
		!strings.Contains(stderr, "error: stale baseline entry: "+doc.StaleBaseline[0].Entry) {
		t.Errorf("stale entry: exit %d\n%s\n%s", code, stdout, stderr)
	}
}

const duplicateTableJS = `
const TABLE = new RegExp('^Table\\(\\s*"([^"]*)"\\s*\\)$');
export default {
  id: "DuplicateTableName",
  collect: {
    SUPER_TYPE_CALL_ENTRY(node, ctx) {
      const m = TABLE.exec(node.text);
      if (m) ctx.emit(m[1], node.parent.parent.name, node.parent.parent);
    },
  },
  finish(index, ctx) {
    for (const key of index.keys()) {
      const [first, ...rest] = index.get(key);
      for (const e of rest) if (e.module !== first.module) ctx.reportAt(e, key + " is already defined by " + first.data + " in " + first.module);
    }
  },
};
`

// detekt tasks whose config switches built-in rules on: they stay off unless selected, and the
// config still configures the custom rules. A two-phase finding round-trips through a written
// baseline (also as a task's configured baseline), and its entry goes stale once fixed; the
// stale check needs a baseline that exists.
func TestCheckDetektTasksCustomOnlyAndBaselines(t *testing.T) {
	dir := t.TempDir()
	users := filepath.Join(dir, "module-a/src/Users.kt")
	fake := filepath.Join(dir, "module-b/src/FakeUsers.kt")
	cfg := filepath.Join(dir, "config/detekt.yml")
	writeTree(t, dir, map[string]string{
		"module-a/src/Users.kt":     "package com.example.a\n\nobject Users : Table(\"users\")\n\nfun answer() = 42\n",
		"module-b/src/FakeUsers.kt": "package com.example.b\n\nobject FakeUsers : Table(\"users\")\n",
		"config/detekt.yml":         "style:\n  FunctionOnlyReturningConstant:\n    active: true\n",
		"config/kestrel-rules.yml":  "ruleSet: project\nscripts: ['*.js']\n",
		"config/duplicateTable.js":  duplicateTableJS,
	})
	baselinePath := filepath.Join(dir, "config/baseline.json")
	task := func(project, src string) map[string]any {
		return map[string]any{"project": project, "task": "detekt", "sources": []string{src}, "config": []string{cfg},
			"buildUponDefaultConfig": true, "basePath": dir, "classpath": []string{}, "baseline": baselinePath}
	}
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{task(":module-a", users), task(":module-b", fake)}})
	const finding, builtin = "users is already defined by Users in :module-a [project:DuplicateTableName]", "[style:FunctionOnlyReturningConstant]"
	// The configured baseline does not exist yet: detekt ignores it, the stale check cannot.
	code, stdout, stderr := checkIn(dir, Options{Format: FormatText})
	if code != 1 || !strings.Contains(stdout, finding) || strings.Contains(stdout, builtin) {
		t.Fatalf("custom only: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, BuiltinRules: &lint.AllBuiltinRules}); code != 1 || !strings.Contains(stdout, finding) || !strings.Contains(stdout, builtin) {
		t.Errorf("all built-in rules: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true}); code != 2 || !strings.Contains(stderr, "does not exist") {
		t.Errorf("stale check of a missing baseline: exit %d\n%s", code, stderr)
	}
	// The custom rule follows the detekt config (here: off for module-b's file).
	other := filepath.Join(dir, "config/other.yml")
	writeTree(t, dir, map[string]string{"config/other.yml": "project:\n  DuplicateTableName:\n    excludes: ['**/FakeUsers.kt']\n"})
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, DetektConfig: other}); code != 0 || strings.Contains(stdout, "DuplicateTableName") {
		t.Errorf("--detekt-config: exit %d\n%s\n%s", code, stdout, stderr)
	}
	// Writing the tasks' configured baseline: the next run reports nothing and nothing is stale.
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, WriteBaseline: baselinePath}); code != 0 || strings.Contains(stdout, "DuplicateTableName") {
		t.Fatalf("--write-baseline: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true}); code != 0 || strings.Contains(stdout, "DuplicateTableName") {
		t.Errorf("configured baseline: exit %d\n%s\n%s", code, stdout, stderr)
	}
	writeTree(t, dir, map[string]string{"module-b/src/FakeUsers.kt": "package com.example.b\n\nobject FakeUsers : Table(\"fake_users\")\n"})
	code, stdout, stderr = checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true})
	if code != 1 || strings.Contains(stdout, "DuplicateTableName") || strings.Count(stderr, "stale baseline entry:") != 1 ||
		!strings.Contains(stderr, `stale baseline entry: "project:DuplicateTableName" "module-b/src/FakeUsers.kt"`) {
		t.Errorf("fixed duplicate: exit %d\n%s\n%s", code, stdout, stderr)
	}
	// --baseline replaces the tasks' baselines; a missing one fails the stale check.
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, Baseline: filepath.Join(dir, "missing.json"), FailOnStaleBaseline: true}); code != 2 || !strings.Contains(stderr, "missing.json does not exist") {
		t.Errorf("missing --baseline: exit %d\n%s", code, stderr)
	}
}

// Without any rule the lint is skipped (built-in rules are opt-in); the baseline options then
// have nothing to work with.
func TestCheckWithoutRulesSkipsTheLint(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	writeTree(t, dir, map[string]string{"A.kt": "package com.example\n\nfun answer() = 42\n"})
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{map[string]any{"project": ":", "task": "detekt", "sources": []string{src}, "config": []string{}, "basePath": dir, "classpath": []string{}}}})
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText}); code != 0 || stdout != "" || !strings.Contains(stderr, "no rule is active") {
		t.Errorf("no rules: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, WriteBaseline: filepath.Join(dir, "b.json")}); code != 2 || !strings.Contains(stderr, "need a lint") {
		t.Errorf("--write-baseline without rules: exit %d\n%s", code, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true}); code != 2 {
		t.Errorf("--fail-on-stale-baseline without a baseline: exit %d\n%s", code, stderr)
	}
}

// A detekt task selection (kestrel.yml or --detekt-task) on a model without detekt tasks fails as
// an unknown task would; a typo in the built-in selection fails with nothing to lint; and
// --write-baseline with --fail-on-stale-baseline is rejected.
func TestCheckLintOptionErrorsWithoutSources(t *testing.T) {
	dir := t.TempDir()
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{}})
	if code, _, stderr := checkIn(dir, Options{Format: FormatText}); code != 0 || !strings.Contains(stderr, "lint skipped") {
		t.Fatalf("empty model: exit %d\n%s", code, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, DetektTasks: []string{"detekt"}}); code != 2 || !strings.Contains(stderr, "no detekt tasks") {
		t.Errorf("--detekt-task: exit %d\n%s", code, stderr)
	}
	writeTree(t, dir, map[string]string{"kestrel.yml": "detektTasks: [detektMain]\n"})
	if code, _, stderr := checkIn(dir, Options{Format: FormatText}); code != 2 || !strings.Contains(stderr, "detektMain") {
		t.Errorf("detektTasks of kestrel.yml: exit %d\n%s", code, stderr)
	}
	writeTree(t, dir, map[string]string{"kestrel.yml": "builtinRules: [potential-bug]\n"})
	if code, _, stderr := checkIn(dir, Options{Format: FormatText}); code != 2 || !strings.Contains(stderr, `"potential-bug"`) {
		t.Errorf("typo in builtinRules: exit %d\n%s", code, stderr)
	}
	typo, err := lint.ParseBuiltinRules("style:NoSuchRule")
	if err != nil {
		t.Fatal(err)
	}
	writeTree(t, dir, map[string]string{"kestrel.yml": "builtinRules: formatting\n"})
	if code, _, stderr := checkIn(dir, Options{Format: FormatText}); code != 0 {
		t.Errorf("detekt 1.x rule set: exit %d\n%s", code, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, BuiltinRules: &typo}); code != 2 || !strings.Contains(stderr, "style:NoSuchRule") {
		t.Errorf("typo in --builtin-rules: exit %d\n%s", code, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, WriteBaseline: filepath.Join(dir, "b.json"), FailOnStaleBaseline: true}); code != 2 || !strings.Contains(stderr, "cannot be combined") {
		t.Errorf("--write-baseline with --fail-on-stale-baseline: exit %d\n%s", code, stderr)
	}
}

// Two detekt tasks in different groups lint the same file with one baseline spelled two ways:
// it is one baseline, and the finding the two tasks report uses one entry, so an entry of count
// 2 with one finding left is reported stale once.
func TestCheckOverlappingTasksShareOneBaseline(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "src/A.kt")
	cfg := filepath.Join(dir, "config/detekt.yml")
	writeTree(t, dir, map[string]string{
		"src/A.kt":                 "package com.example\n\nfun f() {\n    Thread.sleep(10)\n}\n",
		"config/detekt.yml":        "",
		"config/kestrel-rules.yml": "ruleSet: custom\nrules:\n  - id: NoSleep\n    message: use delay\n    match: { pattern: Thread.sleep($MS) }\n",
		"config/baseline.json":     "{\"kestrelBaseline\": 1, \"issues\": [{\"rule\": \"custom:NoSleep\", \"file\": \"src/A.kt\", \"signature\": \"Thread.sleep(10)\", \"count\": 2}]}\n",
	})
	task := func(name string, buildUpon bool, baseline string) map[string]any {
		return map[string]any{"project": ":", "task": name, "sources": []string{src}, "config": []string{cfg},
			"buildUponDefaultConfig": buildUpon, "basePath": dir, "classpath": []string{}, "baseline": baseline}
	}
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{}, "detekt": []any{
		task("detekt", true, filepath.Join(dir, "config/baseline.json")),
		task("detektAll", false, filepath.Join(dir, "src/../config/baseline.json")),
	}})
	code, stdout, stderr := checkIn(dir, Options{Format: FormatText, DetektTasks: []string{"detekt", "detektAll"}, FailOnStaleBaseline: true})
	if code != 1 || strings.Contains(stdout, "NoSleep") || strings.Count(stderr, "stale baseline entry:") != 1 {
		t.Errorf("exit %d\n%s\n%s", code, stdout, stderr)
	}
}
