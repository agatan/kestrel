package harness

import (
	"slices"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
)

// The typed lint without a built-in selection runs the custom rules only: an untyped pattern
// rule and a typed script rule fire, and no detekt/ktlint rule does, although the code breaks
// several of them; selecting all built-in rules adds their findings.
func TestCustomRulesRunWithoutBuiltinRules(t *testing.T) {
	const rules = `scripts: ['rule.js']
rules:
  - id: NoSleep
    message: use delay
    match: { pattern: Thread.sleep($MS) }
`
	const script = `export default {
  id: "NoPrintln",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (ctx.semantic.call(node)?.fqName === "kotlin.io.println") ctx.report(node, "use the logger");
    },
  },
};
`
	const code = `package com.example

fun f() {
    Thread.sleep(10)
    println("x")
}

fun answer() = 42
`
	custom := []string{"4:5 NoSleep use delay", "5:5 NoPrintln use the logger"}
	assertLines(t, lintTypedSelecting(t, lint.BuiltinRules{}, rules, script, code, nil), custom)
	all := lintTypedSelecting(t, lint.AllBuiltinRules, rules, script, code, nil)
	for _, c := range custom {
		if !slices.Contains(all, c) {
			t.Errorf("all built-in rules: custom finding %q missing: %q", c, all)
		}
	}
	if !slices.ContainsFunc(all, func(l string) bool { return strings.Contains(l, "FunctionOnlyReturningConstant") }) {
		t.Errorf("all built-in rules: no built-in finding: %q", all)
	}
}
