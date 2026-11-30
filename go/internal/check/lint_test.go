package check

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/agatan/ktrs/go/internal/oracle"
)

// lintProject writes a project whose detekt tasks use every lint feature of `ktrs check`: a
// detekt 2 task with type resolution, a baseline, custom rules (patterns and a typed script)
// next to its config, a detekt 1.x task with detekt-formatting, maxIssues and weights, a plain
// task covered by the classpath tasks, a script outside the compilations, and ktrs.yml
// (excludes and rule overrides).
func lintProject(t *testing.T, dir string) {
	t.Helper()
	jars := oracle.KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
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
		"config/ktrs-rules.yml": `ruleSet: project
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
		"ktrs.yml": "excludes: ['lib/src/Excluded.kt']\npotential-bugs:\n  UnsafeCallOnNullableType:\n    active: false\n",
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
	if err := os.MkdirAll(abs("build/ktrs"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(abs("build/ktrs/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
}

// rustKtrs is the Rust ktrs binary of the repository ("": none, the test is skipped unless
// KTRS_REQUIRE_ORACLE=1).
func rustKtrs(t *testing.T) string {
	t.Helper()
	repo, err := oracle.RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	bin := filepath.Join(repo, "target/release/ktrs")
	if _, err := os.Stat(bin); err != nil {
		if os.Getenv("KTRS_REQUIRE_ORACLE") == "1" {
			t.Fatalf("no Rust ktrs at %s (cargo build --release -p ktrs)", bin)
		}
		t.Skip("no Rust ktrs")
	}
	return bin
}

var versionLine = regexp.MustCompile(`"version": "[^"]*"`)

// `ktrs check` with the lint on a project using every lint feature: the reports (text, JSON,
// checkstyle) and exit codes of the Go and the Rust ktrs are identical, cold and cached, and
// --fix rewrites the files identically.
func TestCheckLintMatchesRust(t *testing.T) {
	requireJdk(t)
	rust := rustKtrs(t)
	dir := t.TempDir()
	lintProject(t, dir)
	run := func(args ...string) (int, string, string) {
		var code int
		var out, errOut bytes.Buffer
		f := FormatText
		fix := false
		for _, a := range args {
			switch a {
			case "--fix":
				fix = true
			case "json":
				f = FormatJSON
			case "checkstyle":
				f = FormatCheckstyle
			}
		}
		code = Run(dir, Options{Format: f, Fix: fix, Version: "test"}, &out, &errOut)
		return code, out.String(), errOut.String()
	}
	runRust := func(args ...string) (int, string, string) {
		cmd := exec.Command(rust, append([]string{"check", dir}, args...)...)
		var out, errOut bytes.Buffer
		cmd.Stdout, cmd.Stderr = &out, &errOut
		err := cmd.Run()
		code := 0
		if err != nil {
			ee, ok := err.(*exec.ExitError)
			if !ok {
				t.Fatal(err)
			}
			code = ee.ExitCode()
		}
		return code, out.String(), errOut.String()
	}
	for _, args := range [][]string{{}, {"--format", "json"}, {"--format", "checkstyle"}, {}} {
		code, out, errOut := run(args...)
		rcode, rout, rerr := runRust(args...)
		out, rout = versionLine.ReplaceAllString(out, ""), versionLine.ReplaceAllString(rout, "")
		if code != rcode || out != rout {
			t.Errorf("ktrs check %q: exit %d (go) vs %d (rust)\n--- go\n%s\n--- rust\n%s\n--- go stderr\n%s\n--- rust stderr\n%s", args, code, rcode, out, rout, errOut, rerr)
			continue
		}
		t.Logf("ktrs check %q: exit %d, %d lines", args, code, strings.Count(out, "\n"))
		if len(args) == 0 && (!strings.Contains(out, "[project:NoDate]") || strings.Contains(out, "UnsafeCallOnNullableType") || strings.Contains(out, "Excluded.kt") || strings.Contains(out, "Lib.kt:5:14")) {
			t.Errorf("custom script rule, ktrs.yml or baseline not applied:\n%s", out)
		}
	}
	// --fix: each implementation on its own copy of the project.
	goDir, rustDir := filepath.Join(t.TempDir(), "p"), filepath.Join(t.TempDir(), "p")
	for _, d := range []string{goDir, rustDir} {
		lintProject(t, d)
	}
	dir = goDir
	code, out, errOut := run("--fix")
	dir = rustDir
	rcode, rout, _ := runRust("--fix")
	// A correction discarded by an overlapping one is not auto-corrected in Go (R27); the Rust
	// ktrs marks it. The rewritten files are compared below.
	strip := func(s, dir string) string {
		return strings.ReplaceAll(strings.ReplaceAll(s, dir, ""), " (auto-corrected)", "")
	}
	if code != rcode || strip(out, goDir) != strip(rout, rustDir) {
		t.Errorf("--fix: exit %d vs %d\n--- go\n%q\n--- rust\n%q\n%s", code, rcode, out, rout, errOut)
	}
	if !strings.Contains(errOut, "files rewritten") || strings.Contains(errOut, " 0 files rewritten") {
		t.Errorf("--fix rewrote nothing:\n%s", errOut)
	}
	for _, f := range []string{"lib/src/Lib.kt", "lib/src/Excluded.kt", "app/src/App.kt", "app/build.gradle.kts"} {
		g, err1 := os.ReadFile(filepath.Join(goDir, f))
		r, err2 := os.ReadFile(filepath.Join(rustDir, f))
		if err1 != nil || err2 != nil || string(g) != string(r) {
			t.Errorf("--fix %s differs (%v %v):\n--- go\n%s\n--- rust\n%s", f, err1, err2, g, r)
		}
	}
}

// --fix with two task groups on the same file: the second group lints what the first wrote, so
// both corrections end up in the file.
func TestFixOfTwoGroupsKeepsBothCorrections(t *testing.T) {
	requireJdk(t)
	jars := oracle.KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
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
	if err := os.MkdirAll(filepath.Join(dir, "build/ktrs"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/ktrs/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	var stdout, stderr bytes.Buffer
	if code := Run(dir, Options{Format: FormatText, Fix: true, Version: "test"}, &stdout, &stderr); code == 2 {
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
