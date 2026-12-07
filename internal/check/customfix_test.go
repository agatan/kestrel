package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
)

// kestrel check --fix writes the fixes of typed custom rules (a pattern rule with a call
// predicate and a script with requiresTypes) next to the detekt config; without --fix the
// findings fail the build and the file is unchanged. @Suppress keeps a finding's code.
func TestCheckFixesTypedCustomRules(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/Lib.kt")
	code := `package com.example

import java.time.LocalDate

fun today(clock: java.time.Clock) = LocalDate.now()

fun greet(name: String) {
    println("hi " + name)
}

@Suppress("NoPrintln")
fun loud() = println("!")
`
	cfg := filepath.Join(dir, "config/detekt.yml")
	for p, text := range map[string]string{
		src: code,
		cfg: "style:\n  active: false\nnaming:\n  active: false\ncomplexity:\n  active: false\npotential-bugs:\n  active: false\n",
		filepath.Join(dir, "config/kestrel-rules.yml"): `scripts: ['noPrintln.js']
rules:
  - id: InjectedClock
    message: pass the clock
    match:
      call: { callee: java.time.LocalDate.now, argumentCount: 0 }
      inside: { kind: FUN, has: { kind: VALUE_PARAMETER, name: '^clock$' } }
    fix: now(clock)
`,
		filepath.Join(dir, "config/noPrintln.js"): `export default {
  id: "NoPrintln",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (ctx.semantic.call(node)?.fqName === "kotlin.io.println") ctx.report(node, "use print", ctx.fix.replace(node.callee, "print"));
    },
  },
};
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
		"detekt": []any{map[string]any{"project": ":lib", "task": "detektMain", "sources": []string{src}, "config": []string{cfg},
			"buildUponDefaultConfig": true, "basePath": dir, "classpath": jars}},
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
	run := func(fix bool) (int, string) {
		var stdout, stderr bytes.Buffer
		code := Run(dir, Options{Format: FormatText, Fix: fix, Version: "test"}, &stdout, &stderr)
		if code == 2 {
			t.Fatalf("exit 2\n%s", stderr.String())
		}
		return code, stdout.String() + stderr.String()
	}
	read := func() string {
		got, err := os.ReadFile(src)
		if err != nil {
			t.Fatal(err)
		}
		return string(got)
	}
	exit, report := run(false)
	if exit != 1 || !strings.Contains(report, "pass the clock") || !strings.Contains(report, "use print") || read() != code {
		t.Fatalf("without --fix: exit %d\n%s\n%s", exit, report, read())
	}
	exit, report = run(true)
	want := strings.Replace(strings.Replace(code, "LocalDate.now()", "LocalDate.now(clock)", 1), "    println(", "    print(", 1)
	if exit != 0 || read() != want {
		t.Fatalf("--fix: exit %d\n%s\ngot\n%s\nwant\n%s", exit, report, read(), want)
	}
	if exit, report = run(true); exit != 0 || strings.Contains(report, "pass the clock") || strings.Contains(report, "use print") || read() != want {
		t.Errorf("second run: exit %d\n%s", exit, report)
	}
}
