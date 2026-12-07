package check

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/lint"
)

// lintProject writes a project whose detekt tasks use every lint feature of `kestrel check`: a
// detekt 2 task with type resolution, a baseline, custom rules (patterns and a typed script)
// next to its config, a detekt 1.x task with detekt-formatting, maxIssues and weights, a plain
// task covered by the classpath tasks, a script outside the compilations, and kestrel.yml
// (excludes and rule overrides).
func lintProject(t *testing.T, dir string) {
	t.Helper()
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	files := map[string]string{
		"lib/src/Lib.kt": `package lib

import java.util.Date

val answer = 42

class C {
    fun g() = 7
    fun h(x: Int?): Int = x?.let { it + 1 } ?: 0
    fun now() = Date()
    fun s(a: String?) = a!!.length
}

fun  f( a:Int ) = a+1
fun nullable(x: Any?) = x.toString()
fun sleep() { Thread.sleep(100) }
`,
		"lib/src/Excluded.kt": "package lib\n\nfun  excluded( ) = 1\n",
		"app/src/App.kt": `package app

fun main() {
    val s: String = lib.answer.toString()
    println(s)
    val list = listOf(1, 2, 3)
    println(list.map { it * 3 }.filter { it > 4 })
    if (s == s) println("same")
}
`,
		"app/build.gradle.kts": "plugins {\n    kotlin(\"jvm\")\n}\nval x = 5\n",
		"config/detekt.yml": `style:
  MagicNumber:
    active: true
    ignoreNumbers: ['0', '1']
  WildcardImport:
    active: false
ktlint:
  active: true
  FunctionSignature:
    active: true
    autoCorrect: true
  ParameterWrapping:
    autoCorrect: true
`,
		"config/baseline.xml": `<?xml version="1.0" encoding="UTF-8"?>
<SmellBaseline>
  <ManuallySuppressedIssues>
    <ID>MagicNumber:Lib.kt:42</ID>
  </ManuallySuppressedIssues>
  <CurrentIssues>
    <ID>MagicNumber:Lib.kt:C$7</ID>
  </CurrentIssues>
</SmellBaseline>
`,
		"config/kestrel-rules.yml": `ruleSet: project
scripts: ['*.js']
rules:
  - id: NoThreadSleep
    message: "Thread.sleep($MS) blocks"
    match: { pattern: Thread.sleep($MS) }
  - id: NoNullableToString
    message: "$R can be null"
    match:
      pattern: $R.toString()
      call: { callee: kotlin.toString }
`,
		"config/dates.js": `export default {
  id: "NoDate",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const c = ctx.semantic.call(node);
      if (c && c.fqName.startsWith("java.util.Date")) ctx.report(node, "use java.time instead of " + c.fqName);
    },
  },
};
`,
		"config1/detekt.yml": `build:
  maxIssues: 3
  weights:
    style: 0
formatting:
  android: true
  NoMultipleSpaces:
    autoCorrect: true
complexity:
  ComplexCondition:
    threshold: 2
`,
		"kestrel.yml": "excludes: ['lib/src/Excluded.kt']\npotential-bugs:\n  UnsafeCallOnNullableType:\n    active: false\n",
	}
	for name, text := range files {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	abs := func(name string) string { return filepath.Join(dir, name) }
	libOut := abs("lib/build/classes/kotlin/main")
	compilation := func(name string, sources, libraries []string, out string) map[string]any {
		return map[string]any{"project": ":" + name, "projectDir": abs(name), "task": "compileKotlin", "sources": sources,
			"libraries": libraries, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}
	}
	libSources := []string{abs("lib/src/Lib.kt"), abs("lib/src/Excluded.kt")}
	appSources := []string{abs("app/src/App.kt")}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9",
		"compilations": []any{
			compilation("lib", libSources, jars, libOut),
			compilation("app", appSources, append([]string{libOut}, jars...), abs("app/build/classes/kotlin/main")),
		},
		"detekt": []any{
			map[string]any{"project": ":lib", "task": "detekt", "sources": libSources, "config": []string{abs("config/detekt.yml")}, "baseline": abs("config/baseline.xml"),
				"buildUponDefaultConfig": true, "autoCorrect": false, "basePath": dir, "classpath": []string{}},
			map[string]any{"project": ":lib", "task": "detektMain", "sources": libSources, "config": []string{abs("config/detekt.yml")}, "baseline": abs("config/baseline.xml"),
				"buildUponDefaultConfig": true, "autoCorrect": false, "basePath": dir, "classpath": jars},
			map[string]any{"project": ":app", "task": "detektMain", "sources": append(appSources, abs("app/build.gradle.kts")), "config": []string{abs("config1/detekt.yml")},
				"baseline": abs("config1/missing-baseline.xml"), "buildUponDefaultConfig": true, "basePath": dir, "classpath": jars,
				"detektVersion": "1.23.8", "pluginClasspath": []string{abs("plugins/detekt-formatting-1.23.8.jar")}},
		},
	}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(abs("build/kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(abs("build/kestrel/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
}

var versionLine = regexp.MustCompile(`"version": "[^"]*"`)

// checkLintGolden compares got with testdata/check_lint/<name> (KESTREL_LINT_BLESS=1 rewrites it).
func checkLintGolden(t *testing.T, name, got string) {
	t.Helper()
	path := filepath.Join("testdata", "check_lint", name)
	if os.Getenv("KESTREL_LINT_BLESS") == "1" {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != got {
		t.Errorf("%s differs (KESTREL_LINT_BLESS=1 rewrites it after a deliberate change)\n--- want\n%s\n--- got\n%s", path, want, got)
	}
}

// `kestrel check` with the lint on a project using every lint feature: the reports (text, JSON,
// checkstyle) and exit codes, cold and cached, and the files --fix rewrites. Until the cutover
// (2026-12-02) they were compared with the Rust kestrel; the golden files in testdata/check_lint
// are those reports.
func TestCheckLint(t *testing.T) {
	requireJdk(t)
	dir := t.TempDir()
	lintProject(t, dir)
	run := func(dir string, f Format, fix bool) string {
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: f, Fix: fix, Version: "test", BuiltinRules: &lint.AllBuiltinRules}, &out, &errOut)
		if code == 2 {
			t.Fatalf("kestrel check: exit 2\n%s", errOut.String())
		}
		return strings.ReplaceAll(fmt.Sprintf("exit %d\n%s", code, versionLine.ReplaceAllString(out.String(), "")), dir, "$DIR")
	}
	text := run(dir, FormatText, false)
	if !strings.Contains(text, "[project:NoDate]") || strings.Contains(text, "UnsafeCallOnNullableType") || strings.Contains(text, "Excluded.kt") || strings.Contains(text, "Lib.kt:5:14") {
		t.Errorf("custom script rule, kestrel.yml or baseline not applied:\n%s", text)
	}
	checkLintGolden(t, "report.txt", text)
	checkLintGolden(t, "report.json", run(dir, FormatJSON, false))
	checkLintGolden(t, "report.xml", run(dir, FormatCheckstyle, false))
	if cached := run(dir, FormatText, false); cached != text {
		t.Errorf("cached run differs from the cold one:\n--- cold\n%s\n--- cached\n%s", text, cached)
	}
	// --fix on a fresh copy of the project.
	fixDir := filepath.Join(t.TempDir(), "p")
	lintProject(t, fixDir)
	var out, errOut bytes.Buffer
	code := Run(fixDir, Options{Format: FormatText, Fix: true, Version: "test", BuiltinRules: &lint.AllBuiltinRules}, &out, &errOut)
	if !strings.Contains(errOut.String(), "files rewritten") || strings.Contains(errOut.String(), " 0 files rewritten") {
		t.Errorf("--fix rewrote nothing:\n%s", errOut.String())
	}
	var b strings.Builder
	fmt.Fprintf(&b, "exit %d\n%s", code, strings.ReplaceAll(out.String(), fixDir, "$DIR"))
	for _, f := range []string{"lib/src/Lib.kt", "lib/src/Excluded.kt", "app/src/App.kt", "app/build.gradle.kts"} {
		text, err := os.ReadFile(filepath.Join(fixDir, f))
		if err != nil {
			t.Fatal(err)
		}
		fmt.Fprintf(&b, "==== %s ====\n%s", f, text)
	}
	checkLintGolden(t, "fix.txt", b.String())
}

// --fix with two task groups on the same file: the second group lints what the first wrote, so
// both corrections end up in the file.
func TestFixOfTwoGroupsKeepsBothCorrections(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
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
	if err := os.MkdirAll(filepath.Join(dir, "build/kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/kestrel/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	var stdout, stderr bytes.Buffer
	if code := Run(dir, Options{Format: FormatText, Fix: true, Version: "test", BuiltinRules: &lint.AllBuiltinRules}, &stdout, &stderr); code == 2 {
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

// A custom rule using insideLoop is the only type-aware rule of its task: `kestrel check` still
// resolves types for it, so a project's own `forEach` member is not a loop function.
func TestCheckLintResolvesTypesForInsideLoop(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/Repo.kt")
	cfg := filepath.Join(dir, "config/detekt.yml")
	for p, text := range map[string]string{
		src: `package com.example.repo

object Items { fun insert(r: Any) = 1 }
class Batch { fun forEach(f: (Int) -> Unit) = f(1) }
fun saveAll(rows: List<Int>) = rows.forEach { Items.insert(it) }
fun batch(b: Batch) = b.forEach { Items.insert(it) }
`,
		cfg: "style:\n  active: false\n",
		filepath.Join(dir, "config/kestrel-rules.yml"): `rules:
  - id: InsertInLoop
    message: batch the inserts
    match: { pattern: Items.insert($$$), insideLoop: true }
`,
	} {
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out := filepath.Join(dir, "lib/build/classes/kotlin/main")
	model := map[string]any{"rootDir": dir, "gradleVersion": "9",
		"compilations": []any{map[string]any{"project": ":lib", "projectDir": filepath.Join(dir, "lib"), "task": "compileKotlin", "sources": []string{src},
			"libraries": jars, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}},
		"detekt": []any{map[string]any{"project": ":lib", "task": "detektMain", "sources": []string{src}, "config": []string{cfg}, "buildUponDefaultConfig": false, "classpath": jars}},
	}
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
	if code := Run(dir, Options{Format: FormatText, Version: "test", BuiltinRules: &lint.AllBuiltinRules}, &stdout, &stderr); code == 2 {
		t.Fatalf("exit 2\n%s", stderr.String())
	}
	got := stdout.String()
	if !strings.Contains(got, "Repo.kt:5:") || strings.Contains(got, "Repo.kt:6:") {
		t.Errorf("want the stdlib forEach only:\n%s\n%s", got, stderr.String())
	}
}
