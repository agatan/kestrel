package cli

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const fixRulesYAML = `ruleSet: custom
scripts: ['rule.js']
rules:
  - id: NoSleep
    message: "use delay($MS)"
    match: { pattern: Thread.sleep($MS) }
    fix: { replace: "delay($MS)", addImport: kotlinx.coroutines.delay }
`

const fixRuleJS = `export default {
  id: "NoPrintln",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (node.callee?.text === "println") {
        ctx.report(node, "use the logger", [ctx.fix.replace(node.callee, "logger.info"), ctx.fix.addImport("com.example.logger")]);
      }
    },
  },
};
`

// kestrel lint --auto-correct writes the fixes of custom rules (patterns and scripts); without it
// the findings are reported and the file is unchanged; @Suppress keeps a finding's code.
func TestLintAutoCorrectsCustomRules(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	code := "package com.example.app\n\nsuspend fun f() {\n    Thread.sleep(10)\n    println(\"x\")\n}\n\n@Suppress(\"NoPrintln\")\nfun g() = println(1)\n"
	for name, text := range map[string]string{"kestrel-rules.yml": fixRulesYAML, "rule.js": fixRuleJS, "A.kt": code} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	// Only the custom rules: the built-in rules would correct the file too.
	cfg := filepath.Join(dir, "detekt.yml")
	if err := os.WriteFile(cfg, []byte("style:\n  active: false\npotential-bugs:\n  active: false\ncomplexity:\n  active: false\nnaming:\n  active: false\nexceptions:\n  active: false\nperformance:\n  active: false\nempty-blocks:\n  active: false\ncomments:\n  active: false\ncoroutines:\n  active: false\nktlint:\n  active: false\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	run := func(extra ...string) (int, string, string) {
		var out, errOut bytes.Buffer
		args := append([]string{"lint", "--base", dir, "--config", cfg, "--rules", filepath.Join(dir, "kestrel-rules.yml")}, extra...)
		code := Run(Env{Args: append(args, src), Stdout: &out, Stderr: &errOut})
		return code, out.String(), errOut.String()
	}
	read := func() string {
		b, err := os.ReadFile(src)
		if err != nil {
			t.Fatal(err)
		}
		return string(b)
	}
	exit, out, stderr := run()
	if exit != 1 || !strings.Contains(out, "A.kt:4:5: use delay(10) [custom:NoSleep]") || !strings.Contains(out, "A.kt:5:5: use the logger [custom:NoPrintln]") || strings.Contains(out, "A.kt:9:") || read() != code {
		t.Fatalf("without --auto-correct: exit %d\n%s\n%s\n%s", exit, out, stderr, read())
	}
	exit, out, stderr = run("--auto-correct")
	want := "package com.example.app\n\nimport kotlinx.coroutines.delay\nimport com.example.logger\n\nsuspend fun f() {\n    delay(10)\n    logger.info(\"x\")\n}\n\n@Suppress(\"NoPrintln\")\nfun g() = println(1)\n"
	if exit != 0 || read() != want {
		t.Fatalf("--auto-correct: exit %d\n%s\n%s\ngot\n%s\nwant\n%s", exit, out, stderr, read(), want)
	}
	// Idempotent: the corrected file has no findings left.
	if exit, out, stderr = run("--auto-correct"); exit != 0 || strings.TrimSpace(out) != "" || read() != want {
		t.Errorf("second run: exit %d\n%s\n%s", exit, out, stderr)
	}
}
