package lint

import (
	"strings"
	"testing"
)

// autocorrect lints code with rules under --auto-correct and applies the fixes like `kestrel lint
// --auto-correct` (nil text: unchanged).
func autocorrect(t *testing.T, rules []CustomRule, config, code string) ([]Issue, string) {
	t.Helper()
	cfg, err := ParseConfig(config)
	if err != nil {
		t.Fatal(err)
	}
	e, err := NewEngine(nil, cfg, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(rules, cfg); err != nil {
		t.Fatal(err)
	}
	e.Autocorrect = true
	issues, err := e.LintFiles([]Source{{Path: "/project/src/Test.kt", Text: []byte(code)}})
	if err != nil {
		t.Fatal(err)
	}
	var ptrs []*Issue
	for i := range issues {
		if len(issues[i].Edits) > 0 {
			ptrs = append(ptrs, &issues[i])
		}
	}
	fixed := ApplyEdits([]byte(code), ptrs)
	if fixed == nil {
		return issues, code
	}
	return issues, string(fixed)
}

func yamlRules(t *testing.T, y string) []CustomRule {
	t.Helper()
	rules, err := ParseCustomRules(y)
	if err != nil {
		t.Fatal(err)
	}
	return rules
}

// corrected is the fixed text of code; the fixes converge: a second pass changes nothing.
func corrected(t *testing.T, rules []CustomRule, config, code string) string {
	t.Helper()
	_, fixed := autocorrect(t, rules, config, code)
	if _, again := autocorrect(t, rules, config, fixed); again != fixed {
		t.Errorf("second pass changed\n%s\ninto\n%s", fixed, again)
	}
	return fixed
}

func textEq(t *testing.T, got, want string) {
	t.Helper()
	if got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}

func TestYAMLFixInterpolatesMetavariables(t *testing.T) {
	rules := yamlRules(t, `
rules:
  - id: NoSleep
    message: "use delay($MS)"
    match: { pattern: Thread.sleep($MS) }
    fix: "delay($MS)"
  - id: NoPrintln
    message: no println
    match: { pattern: "println($$$ARGS)" }
    fix: { replace: "logger.info($$$ARGS)" }
`)
	code := "suspend fun f(x: Int) {\n    Thread.sleep(x * 2)\n    println(\"a\",   x)\n    println()\n}\n"
	issues, fixed := autocorrect(t, rules, "", code)
	for _, i := range issues {
		if !i.AutoCorrected {
			t.Errorf("%s at %d:%d not auto-corrected", i.Rule, i.Line, i.Column)
		}
	}
	textEq(t, fixed, "suspend fun f(x: Int) {\n    delay(x * 2)\n    logger.info(\"a\",   x)\n    logger.info()\n}\n")
	textEq(t, corrected(t, rules, "", code), fixed)
	// Kotlin string templates are literal text.
	rules = yamlRules(t, "rules:\n  - id: A\n    message: m\n    match: { pattern: greet($N) }\n    fix: 'println(\"hi $name ${$N}\")'\n")
	textEq(t, corrected(t, rules, "", "fun f() = greet(user)\n"), "fun f() = println(\"hi $name ${user}\")\n")
}

func TestYAMLFixDeleteAndInsert(t *testing.T) {
	rules := yamlRules(t, `
rules:
  - id: NoDebug
    message: no debug output
    match: { pattern: debug($$$) }
    fix: { delete: true }
  - id: Checked
    message: wrap
    match: { pattern: risky($X), not: { inside: { kind: LAMBDA_EXPRESSION } } }
    fix: { insertBefore: "checked { ", insertAfter: " }" }
`)
	code := "fun f() {\n    debug(1)\n    val y = 2; debug(y)\n    risky(y)\n}\n"
	textEq(t, corrected(t, rules, "", code), "fun f() {\n    val y = 2; \n    checked { risky(y) }\n}\n")
}

func TestYAMLFixAddsImports(t *testing.T) {
	rules := yamlRules(t, `
rules:
  - id: NoLocalDateNow
    message: inject a clock
    match: { pattern: LocalDate.now() }
    fix: { replace: "LocalDate.now(clock)", addImport: [java.time.Clock, java.time.LocalDate] }
`)
	for _, c := range []struct{ code, want string }{
		// In sorted position among the imports; an existing import is not repeated.
		{"package com.example\n\nimport java.time.LocalDate\n\nfun f() = LocalDate.now()\nfun g() = LocalDate.now()\n",
			"package com.example\n\nimport java.time.Clock\nimport java.time.LocalDate\n\nfun f() = LocalDate.now(clock)\nfun g() = LocalDate.now(clock)\n"},
		{"package com.example\n\nimport com.example.a.A\nimport java.util.UUID\n\nfun f() = LocalDate.now()\n",
			"package com.example\n\nimport com.example.a.A\nimport java.time.Clock\nimport java.time.LocalDate\nimport java.util.UUID\n\nfun f() = LocalDate.now(clock)\n"},
		{"package com.example\n\nimport com.example.a.A\n\nfun f() = LocalDate.now()\n",
			"package com.example\n\nimport com.example.a.A\nimport java.time.Clock\nimport java.time.LocalDate\n\nfun f() = LocalDate.now(clock)\n"},
		// A star import covers it.
		{"package com.example\n\nimport java.time.*\n\nfun f() = LocalDate.now()\n",
			"package com.example\n\nimport java.time.*\n\nfun f() = LocalDate.now(clock)\n"},
		// After the package directive.
		{"package com.example\n\nfun f() = LocalDate.now()\n",
			"package com.example\n\nimport java.time.Clock\nimport java.time.LocalDate\n\nfun f() = LocalDate.now(clock)\n"},
		// At the start of a file without a package.
		{"fun f() = LocalDate.now()\n", "import java.time.Clock\nimport java.time.LocalDate\n\nfun f() = LocalDate.now(clock)\n"},
		// After file annotations.
		{"@file:JvmName(\"X\")\n\nfun f() = LocalDate.now()\n",
			"@file:JvmName(\"X\")\n\nimport java.time.Clock\nimport java.time.LocalDate\n\nfun f() = LocalDate.now(clock)\n"},
	} {
		textEq(t, corrected(t, rules, "", c.code), c.want)
	}
	// Another Clock is imported: the fix would not compile, so it is not made.
	code := "import com.example.Clock\n\nfun f() = LocalDate.now()\n"
	issues, fixed := autocorrect(t, rules, "", code)
	textEq(t, fixed, code)
	if len(issues) != 1 || issues[0].AutoCorrected || len(issues[0].Edits) > 0 {
		t.Errorf("conflicting import: %+v", issues)
	}
}

func TestCustomFixRespectsSuppressAndSettings(t *testing.T) {
	rules := yamlRules(t, "rules:\n  - id: NoSleep\n    message: m\n    match: { pattern: Thread.sleep($MS) }\n    fix: delay($MS)\n")
	code := "@Suppress(\"NoSleep\")\nfun f() { Thread.sleep(1) }\nfun g() { Thread.sleep(2) }\n"
	issues, fixed := autocorrect(t, rules, "", code)
	textEq(t, fixed, "@Suppress(\"NoSleep\")\nfun f() { Thread.sleep(1) }\nfun g() { delay(2) }\n")
	if len(issues) != 1 || !issues[0].AutoCorrected {
		t.Errorf("%+v", issues)
	}
	// detekt.yml can turn the correction off; the finding is reported and fails the build.
	issues, fixed = autocorrect(t, rules, "custom:\n  NoSleep:\n    autoCorrect: false\n", code)
	textEq(t, fixed, code)
	if len(issues) != 1 || issues[0].AutoCorrected || len(issues[0].Edits) > 0 {
		t.Errorf("autoCorrect: false: %+v", issues)
	}
	// Without --auto-correct the findings carry no edits.
	for _, i := range lintWithCustom(t, rules, "", "/project/src/Test.kt", code) {
		if i.AutoCorrected || len(i.Edits) > 0 {
			t.Errorf("without --auto-correct: %+v", i)
		}
	}
}

// Overlapping matches: the outer fix applies, the inner one is not made (and not marked
// auto-corrected); the next run fixes it.
func TestOverlappingCustomFixes(t *testing.T) {
	rules := yamlRules(t, "rules:\n  - id: Wrap\n    message: m\n    match: { pattern: old($X) }\n    fix: { replace: new($X), addImport: com.example.new }\n")
	code := "fun f() = old(old(1))\n"
	issues, fixed := autocorrect(t, rules, "", code)
	textEq(t, fixed, "import com.example.new\n\nfun f() = new(old(1))\n")
	if len(issues) != 2 || !issues[0].AutoCorrected || issues[1].AutoCorrected {
		t.Errorf("%+v", issues)
	}
	textEq(t, corrected(t, rules, "", fixed), "import com.example.new\n\nfun f() = new(new(1))\n")
}

func TestSelectEdits(t *testing.T) {
	src := []byte("0123456789")
	apply := func(issues ...*Issue) string { return string(ApplyEdits(src, issues)) }
	edit := func(s, e uint32, r string) Edit { return Edit{Start: s, End: e, Replacement: r} }
	// Non-atomic issues apply edit by edit (detekt): the second edit of b still applies.
	a := &Issue{Edits: []Edit{edit(2, 5, "A")}, AutoCorrected: true}
	b := &Issue{Edits: []Edit{edit(3, 4, "B"), edit(7, 8, "B")}, AutoCorrected: true}
	textEq(t, apply(a, b), "01A56B89")
	// An atomic issue applies all or nothing.
	b.AtomicFix = true
	textEq(t, apply(a, b), "01A56789")
	unmarkDiscardedCorrections([]*Issue{a, b})
	if !a.AutoCorrected || b.AutoCorrected {
		t.Errorf("a %v b %v", a.AutoCorrected, b.AutoCorrected)
	}
	// An accepted atomic fix reserves its later edits against later issues.
	c := &Issue{Edits: []Edit{edit(1, 2, "C"), edit(6, 8, "C")}, AtomicFix: true}
	d := &Issue{Edits: []Edit{edit(5, 7, "D")}}
	textEq(t, apply(c, d), "0C2345C89")
	// The same import added by two fixes is inserted once.
	imp := edit(0, 0, "I")
	e := &Issue{Edits: []Edit{imp, edit(1, 2, "E")}, AtomicFix: true}
	f := &Issue{Edits: []Edit{imp, edit(3, 4, "F")}, AtomicFix: true}
	textEq(t, apply(e, f), "I0E2F456789")
}

func TestInvalidYAMLFixes(t *testing.T) {
	rule := func(match, fix string) string {
		return "rules:\n  - id: A\n    message: m\n    match: " + match + "\n    fix: " + fix + "\n"
	}
	for y, want := range map[string]string{
		rule("{ pattern: f($X) }", "g($Y)"):                                "references `$Y`, which the rule's `match` does not bind",
		rule("{ pattern: f($X), not: { pattern: f($Y) } }", "g($Y)"):       "references `$Y`",
		rule("{ pattern: f($X), inside: { pattern: g($Y) } }", "g($Y)"):    "references `$Y`",
		rule("{ any: [{ pattern: f($X) }, { pattern: g($Y) }] }", "h($X)"): "references `$X`",
		rule("{ pattern: f($_) }", "g($_)"):                                "`$_` matches without binding",
		rule("{ pattern: f($$$) }", "g($$$)"):                              "`$$$` without a name",
		rule("{ pattern: f($X) }", "{ replace: g($X), delete: true }"):     "cannot both `replace` and `delete`",
		rule("{ pattern: f($X) }", "{ replace: g($X), insertAfter: x }"):   "cannot be combined",
		rule("{ pattern: f($X) }", "{ delete: false }"):                    "`fix.delete` must be `true`",
		rule("{ pattern: f($X) }", "{ replce: g }"):                        "unknown key `fix.replce`",
		rule("{ pattern: f($X) }", "{}"):                                   "`fix` needs `replace`",
		rule("{ pattern: f($X) }", "{ replace: g, addImport: 'Clock' }"):   "`Clock` is not a fully qualified name",
		rule("{ pattern: f($X) }", "{ replace: g, addImport: 'a.b c' }"):   "not a fully qualified name",
		rule("{ pattern: f($X) }", "[g]"):                                  "`fix` must be a replacement string or a mapping",
		rule("{ pattern: f($X) }", "{ replace: [g] }"):                     "`fix.replace` must be a string",
	} {
		_, err := ParseCustomRules(y)
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%q: %v, want %q", y, err, want)
		}
	}
	// Bound: patterns, all parts of `all`, metavariables every `any` alternative binds, call
	// argument matchers.
	for _, y := range []string{
		rule("{ all: [{ pattern: f($X) }, { has: { pattern: g($Y) } }] }", "h($X)"),
		rule("{ any: [{ pattern: f($X) }, { pattern: g($X) }] }", "h($X)"),
		rule("{ call: { callee: a.f, arguments: { 0: { pattern: $X } } } }", "h($X)"),
	} {
		if _, err := ParseCustomRules(y); err != nil {
			t.Errorf("%q: %v", y, err)
		}
	}
}

const fixPrintlnJS = `
export default {
  id: "NoPrintln",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (node.callee?.text !== "println") return;
      const mode = ctx.options.mode;
      if (mode === "single") ctx.report(node, "no println", ctx.fix.replace(node.callee, "log"));
      else if (mode === "multi") ctx.report(node, "no println", [
        ctx.fix.replace(node.callee, "logger.info"),
        ctx.fix.insertBefore(node, "/* was println */ "),
        ctx.fix.addImport("com.example.logger"),
      ]);
      else if (mode === "delete") ctx.report(node, "no println", ctx.fix.delete(node));
      else if (mode === "after") ctx.report(node, "no println", ctx.fix.insertAfter(node, " // TODO"));
      else if (mode === "range") ctx.report(node, "no println", ctx.fix.replaceRange(node.range[0], node.range[0] + 7, "print"));
      else if (mode === "none") ctx.report(node, "no println");
      else if (mode === "empty") ctx.report(node, "no println", []);
      else if (mode === "both") {
        ctx.report(node, "first", ctx.fix.replace(node, "a()"));
        ctx.report(node, "second", ctx.fix.replace(node, "b()"));
      }
    },
  },
};
`

func scriptRulesOf(t *testing.T, js string) []CustomRule {
	t.Helper()
	_, paths := writeScripts(t, [2]string{"rule.js", js})
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	return rules
}

func TestScriptFixes(t *testing.T) {
	rules := scriptRulesOf(t, fixPrintlnJS)
	code := "package com.example.app\n\nfun f() {\n    println(1)\n}\n"
	mode := func(m string) string { return "custom:\n  NoPrintln:\n    mode: " + m + "\n" }
	for m, want := range map[string]string{
		"single": "package com.example.app\n\nfun f() {\n    log(1)\n}\n",
		"multi":  "package com.example.app\n\nimport com.example.logger\n\nfun f() {\n    /* was println */ logger.info(1)\n}\n",
		"delete": "package com.example.app\n\nfun f() {\n    \n}\n",
		"after":  "package com.example.app\n\nfun f() {\n    println(1) // TODO\n}\n",
		"range":  "package com.example.app\n\nfun f() {\n    print(1)\n}\n",
		"none":   code,
		"empty":  code,
	} {
		issues, fixed := autocorrect(t, rules, mode(m), code)
		textEq(t, fixed, want)
		if len(issues) != 1 || issues[0].AutoCorrected != (fixed != code) {
			t.Errorf("%s: %+v", m, issues)
		}
	}
	// Two fixes of one node: the first applies, the second stays a finding.
	issues, fixed := autocorrect(t, rules, mode("both"), code)
	textEq(t, fixed, "package com.example.app\n\nfun f() {\n    a()\n}\n")
	if len(issues) != 2 || !issues[0].AutoCorrected || issues[1].AutoCorrected {
		t.Errorf("both: %+v", issues)
	}
	// @Suppress keeps the code as it is.
	suppressed := "@Suppress(\"NoPrintln\")\nfun f() {\n    println(1)\n}\n"
	issues, fixed = autocorrect(t, rules, mode("multi"), suppressed)
	textEq(t, fixed, suppressed)
	if len(issues) != 0 {
		t.Errorf("suppressed: %+v", issues)
	}
	// Without --auto-correct: reported, no edits.
	cfg := mode("single")
	for _, i := range lintWithCustom(t, rules, cfg, "/project/src/Test.kt", code) {
		if i.AutoCorrected || len(i.Edits) > 0 {
			t.Errorf("without --auto-correct: %+v", i)
		}
	}
}

// Invalid fixes fail the run with the script's error; the file is not touched.
func TestInvalidScriptFixesAreErrors(t *testing.T) {
	for fix, want := range map[string]string{
		"ctx.fix.replaceRange(0, 1e6, 'x')":                               "invalid fix offset",
		"ctx.fix.replaceRange(5, 2, 'x')":                                 "start is after end",
		"ctx.fix.replaceRange(-1, 2, 'x')":                                "invalid fix offset",
		"ctx.fix.replaceRange(0.5, 2, 'x')":                               "invalid fix offset",
		"ctx.fix.replaceRange('a', 2, 'x')":                               "must be a number",
		"ctx.fix.replaceRange(14, 15, 'x')":                               "not on a character boundary",
		"[ctx.fix.replace(node, 'a'), ctx.fix.replace(node.callee, 'b')]": "overlap",
		"{ start: 0, end: 1, text: 'x' }":                                 "a fix is an edit of ctx.fix",
		"ctx.fix.addImport('Clock')":                                      "not a fully qualified name",
		"ctx.fix.replace({ range: [0, 1] }, 'x')":                         "ctx.fix.replace: expected a node",
	} {
		js := "export default { id: \"Bad\", visit: { CALL_EXPRESSION(node, ctx) { ctx.report(node, \"m\", " + fix + "); } } };"
		rules := scriptRulesOf(t, js)
		// "é" makes offset 14 the middle of a character.
		err := lintWithCustomErr(t, rules, "fun f() = g(\"é\")")
		if err == nil || !strings.Contains(err.Error(), "script rule Bad") || !strings.Contains(err.Error(), want) {
			t.Errorf("%s: %v, want %q", fix, err, want)
		}
	}
}

func TestValidateFixEdits(t *testing.T) {
	text := []byte("abcdef")
	edits, err := validateFixEdits(text, []Edit{{Start: 4, End: 4, Replacement: "x"}, {Start: 1, End: 2}, {Start: 4, End: 6}, {Start: 2, End: 2}})
	if err != nil {
		t.Fatal(err)
	}
	if edits[0].Start != 1 || edits[1].Start != 2 || edits[2].End != 4 || edits[3].End != 6 {
		t.Errorf("%+v", edits)
	}
	for _, bad := range [][]Edit{{{Start: 1, End: 3}, {Start: 2, End: 2}}, {{Start: 0, End: 7}}} {
		if _, err := validateFixEdits(text, bad); err == nil {
			t.Errorf("%+v accepted", bad)
		}
	}
}

func TestAddImportPlacement(t *testing.T) {
	rule := func(id, fq string) string {
		return "  - id: " + id + "\n    message: m\n    match: { pattern: " + id + "() }\n    fix: { replace: done(), addImport: " + fq + " }\n"
	}
	rules := yamlRules(t, "rules:\n"+rule("A", "com.example.a.A")+rule("B", "com.example.b.B")+rule("Lst", "kotlin.collections.List")+
		rule("Thr", "java.lang.Thread")+rule("Same", "com.example.app.Same"))
	for _, c := range []struct{ code, want string }{
		// Imports added by two fixes to a file without package or imports form one block.
		{"fun f() {\n    A()\n    B()\n}\n", "import com.example.a.A\nimport com.example.b.B\n\nfun f() {\n    done()\n    done()\n}\n"},
		// After the package directive, @file annotations stay first.
		{"@file:JvmName(\"F\")\n\npackage com.example.app\n\nfun f() {\n    B()\n    A()\n}\n",
			"@file:JvmName(\"F\")\n\npackage com.example.app\n\nimport com.example.b.B\nimport com.example.a.A\n\nfun f() {\n    done()\n    done()\n}\n"},
		// Default imports and the file's own package need no import.
		{"package com.example.app\n\nfun f() {\n    Lst()\n    Thr()\n    Same()\n}\n", "package com.example.app\n\nfun f() {\n    done()\n    done()\n    done()\n}\n"},
	} {
		textEq(t, corrected(t, rules, "", c.code), c.want)
	}
	// The fix replaces the code at the start of the file: the import takes its blank line along.
	rules = yamlRules(t, "rules:\n  - id: L\n    message: m\n    match: { kind: FUN, name: '^legacy$' }\n    fix: { replace: 'fun modern() = Unit', addImport: com.example.X }\n")
	textEq(t, corrected(t, rules, "", "fun legacy() {}\n"), "import com.example.X\n\nfun modern() = Unit\n")
}

func TestRemoveImportIfUnused(t *testing.T) {
	rules := yamlRules(t, `
rules:
  - id: NewClock
    message: m
    match: { pattern: OldClock.now() }
    fix: { replace: Clock.now(), addImport: com.example.time.Clock, removeImport: com.example.legacy.OldClock }
`)
	head := "package com.example.app\n\nimport com.example.legacy.OldClock\nimport com.example.util.Other\n\n"
	for _, c := range []struct{ code, want string }{
		// The last use goes: the import goes too, the new one takes its place in order.
		{head + "fun f() = OldClock.now()\n", "package com.example.app\n\nimport com.example.time.Clock\nimport com.example.util.Other\n\nfun f() = Clock.now()\n"},
		// Still used elsewhere (code, or only a comment): kept.
		{head + "fun f() = OldClock.now()\nval c: OldClock? = null\n",
			"package com.example.app\n\nimport com.example.legacy.OldClock\nimport com.example.time.Clock\nimport com.example.util.Other\n\nfun f() = Clock.now()\nval c: OldClock? = null\n"},
		{head + "/** See [OldClock]. */\nfun f() = OldClock.now()\n",
			"package com.example.app\n\nimport com.example.legacy.OldClock\nimport com.example.time.Clock\nimport com.example.util.Other\n\n/** See [OldClock]. */\nfun f() = Clock.now()\n"},
		// Two uses fixed in one run: each fix sees the other use, the import stays.
		{head + "fun f() = OldClock.now()\nfun g() = OldClock.now()\n",
			"package com.example.app\n\nimport com.example.legacy.OldClock\nimport com.example.time.Clock\nimport com.example.util.Other\n\nfun f() = Clock.now()\nfun g() = Clock.now()\n"},
		// The last import goes; an aliased import is never removed.
		{"import com.example.legacy.OldClock\n\nfun f() = OldClock.now()\n", "import com.example.time.Clock\n\nfun f() = Clock.now()\n"},
		{"import com.example.legacy.OldClock as OldClock\n\nfun f() = OldClock.now()\n",
			"import com.example.legacy.OldClock as OldClock\nimport com.example.time.Clock\n\nfun f() = Clock.now()\n"},
	} {
		textEq(t, corrected(t, rules, "", c.code), c.want)
	}
	if _, err := ParseCustomRules("rules:\n  - id: A\n    message: m\n    match: { pattern: f() }\n    fix: { removeImport: [Bad] }\n"); err == nil || !strings.Contains(err.Error(), "`fix.removeImport`: `Bad`") {
		t.Errorf("%v", err)
	}
}

func TestYAMLFixOptions(t *testing.T) {
	rules := yamlRules(t, `
rules:
  - id: InjectClock
    message: m
    options: { clockName: clock, retries: 3 }
    match: { pattern: LocalDate.now() }
    fix: "LocalDate.now(${options.clockName}) /* ${options.retries} */"
`)
	code := "fun f() = LocalDate.now()\n"
	textEq(t, corrected(t, rules, "", code), "fun f() = LocalDate.now(clock) /* 3 */\n")
	textEq(t, corrected(t, rules, "custom:\n  InjectClock:\n    clockName: fixedClock\n", code), "fun f() = LocalDate.now(fixedClock) /* 3 */\n")
	// A missing or non-scalar option fails the configuration with the rule's name.
	for config, want := range map[string]string{
		"custom:\n  InjectClock:\n    clockName: [a, b]\n": "`${options.clockName}`, which is not a string",
	} {
		cfg, err := ParseConfig(config)
		if err != nil {
			t.Fatal(err)
		}
		e, err := NewEngine(nil, cfg, "/project")
		if err != nil {
			t.Fatal(err)
		}
		if err := e.AddCustomRules(rules, cfg); err == nil || !strings.Contains(err.Error(), want) || !strings.Contains(err.Error(), "InjectClock") {
			t.Errorf("%q: %v", config, err)
		}
	}
	missing := yamlRules(t, "rules:\n  - id: A\n    message: m\n    match: { pattern: f() }\n    fix: g(${options.name})\n")
	cfg, _ := ParseConfig("")
	e, err := NewEngine(nil, cfg, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(missing, cfg); err == nil || !strings.Contains(err.Error(), "the rule has no option `name`") {
		t.Errorf("missing option: %v", err)
	}
	for y, want := range map[string]string{
		"rules:\n  - id: A\n    message: m\n    match: { pattern: f() }\n    fix: g(${options.})\n":                      "must name an option",
		"rules:\n  - id: A\n    message: m\n    match: { pattern: f() }\n    fix: g(${options.a-b})\n":                   "must name an option",
		"rules:\n  - id: A\n    message: m\n    options: { active: false }\n    match: { pattern: f() }\n    fix: g()\n": "`options.active` is a rule setting",
		"rules:\n  - id: A\n    message: m\n    options: [a]\n    match: { pattern: f() }\n    fix: g()\n":               "`options` must be a mapping",
	} {
		if _, err := ParseCustomRules(y); err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%q: %v, want %q", y, err, want)
		}
	}
}

const argumentsJS = `
export default {
  id: "Args",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (node.callee?.text !== "f") return;
      const o = ctx.options;
      if (o.op === "add") ctx.report(node, "m", ctx.fix.addArgument(node, o.arg));
      else if (o.op === "remove") ctx.report(node, "m", ctx.fix.removeArgument(node, o.key));
      else if (o.op === "removeImport") ctx.report(node, "m", [ctx.fix.replace(node.callee, "g"), ctx.fix.removeImportIfUnused("com.example.f")]);
      else if (o.op === "notCall") ctx.report(node, "m", ctx.fix.addArgument(node.callee, "x"));
      else if (o.op === "both") ctx.report(node, "m", [ctx.fix.removeArgument(node, 0), ctx.fix.addArgument(node, "x")]);
    },
  },
};
`

func TestScriptArgumentFixes(t *testing.T) {
	rules := scriptRulesOf(t, argumentsJS)
	add := func(arg string) string { return "custom:\n  Args:\n    op: add\n    arg: '" + arg + "'\n" }
	remove := func(key string) string { return "custom:\n  Args:\n    op: remove\n    key: " + key + "\n" }
	for _, c := range []struct{ config, code, want string }{
		{add("x"), "val v = f()", "val v = f(x)"},
		{add("x"), "val v = f(a)", "val v = f(a, x)"},
		{add("x"), "val v = f(a,)", "val v = f(a, x,)"},
		{add("x"), "val v = f(\n    a,\n)", "val v = f(\n    a,\n    x,\n)"},
		{add("x"), "val v = f(\n    a\n)", "val v = f(\n    a,\n    x\n)"},
		{add("x"), "val v = f { 1 }", "val v = f(x) { 1 }"},
		{add("x"), "val v = f<Int> { 1 }", "val v = f<Int>(x) { 1 }"},
		{add("x"), "val v = f(a) { 1 }", "val v = f(a, x) { 1 }"},
		// An end-of-line comment stays on its argument's line.
		{add("x"), "val v = f(\n    a // first\n)", "val v = f(\n    a, // first\n    x\n)"},
		{add("x"), "val v = f(\n    a, // first\n)", "val v = f(\n    a, // first\n    x,\n)"},
		{add("name = 1"), "val v = o.f(a)", "val v = o.f(a, name = 1)"},
		{remove("0"), "val v = f(a)", "val v = f()"},
		{remove("0"), "val v = f(a, b, c)", "val v = f(b, c)"},
		{remove("1"), "val v = f(a, b, c)", "val v = f(a, c)"},
		{remove("2"), "val v = f(a, b, c)", "val v = f(a, b)"},
		{remove("b"), "val v = f(a = 1, b = 2)", "val v = f(a = 1)"},
		{remove("a"), "val v = f(a = 1, b = 2)", "val v = f(b = 2)"},
		{remove("0"), "val v = f(\n    a,\n    b,\n)", "val v = f(\n    b,\n)"},
		{remove("1"), "val v = f(\n    a,\n    b,\n)", "val v = f(\n    a,\n)"},
		{remove("0"), "val v = f(\n    a,\n)", "val v = f()"},
		{"custom:\n  Args:\n    op: removeImport\n", "import com.example.f\n\nval v = f()\n", "val v = g()\n"},
		{"custom:\n  Args:\n    op: removeImport\n", "import com.example.f\n\nval v = f()\nval w = ::f\n", "import com.example.f\n\nval v = g()\nval w = ::f\n"},
	} {
		_, fixed := autocorrect(t, rules, c.config, c.code)
		textEq(t, fixed, c.want)
	}
	for config, want := range map[string]string{
		remove("5"):                           "no argument at index 5 (the call has 3 in parentheses)",
		remove("c"):                           "no argument named `c`",
		remove("1.5"):                         "expected a parameter name or an argument index",
		"custom:\n  Args:\n    op: notCall\n": "ctx.fix.addArgument: expected a call",
		// Removing and adding an argument of one call in one fix would make `f(, x)`.
		"custom:\n  Args:\n    op: both\n": "overlap",
	} {
		cfg, err := ParseConfig(config)
		if err != nil {
			t.Fatal(err)
		}
		e, err := NewEngine(nil, cfg, "/project")
		if err != nil {
			t.Fatal(err)
		}
		if err := e.AddCustomRules(rules, cfg); err != nil {
			t.Fatal(err)
		}
		_, err = e.LintFiles([]Source{{Path: "/project/src/Test.kt", Text: []byte("val v = f(a, b, c)")}})
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%q: %v, want %q", config, err, want)
		}
	}
}

// Fixes made in one pass never import a name twice or two declarations with one simple name,
// and an import one fix removes is not mentioned by another fix.
func TestImportsAcrossFixes(t *testing.T) {
	rule := func(id, imports string) string {
		return "  - id: " + id + "\n    message: m\n    match: { pattern: " + id + "() }\n    fix: { replace: done(), addImport: " + imports + " }\n"
	}
	rules := yamlRules(t, "rules:\n"+rule("Both", "[com.example.a.A, com.example.b.B]")+rule("OnlyA", "com.example.a.A"))
	for _, code := range []string{
		"import com.example.z.Z\n\nfun f() {\n    Both()\n    OnlyA()\n}\n",
		"import com.example.z.Z\n\nfun f() {\n    OnlyA()\n    Both()\n}\n",
	} {
		textEq(t, corrected(t, rules, "", code), "import com.example.a.A\nimport com.example.b.B\nimport com.example.z.Z\n\nfun f() {\n    done()\n    done()\n}\n")
	}
	textEq(t, corrected(t, rules, "", "package com.example.app\n\nfun f() {\n    OnlyA()\n    Both()\n}\n"),
		"package com.example.app\n\nimport com.example.a.A\nimport com.example.b.B\n\nfun f() {\n    done()\n    done()\n}\n")

	// Two Foo from different packages: the first fix is made, the second stays a finding (and
	// is not made in the next run either: Foo is imported by then).
	rules = yamlRules(t, "rules:\n"+rule("UseA", "com.example.a.Foo")+rule("UseB", "com.example.b.Foo"))
	code := "fun f() {\n    UseA()\n    UseB()\n}\n"
	issues, fixed := autocorrect(t, rules, "", code)
	textEq(t, fixed, "import com.example.a.Foo\n\nfun f() {\n    done()\n    UseB()\n}\n")
	if len(issues) != 2 || !issues[0].AutoCorrected || issues[1].AutoCorrected {
		t.Errorf("%+v", issues)
	}
	textEq(t, corrected(t, rules, "", fixed), fixed)

	// One fix removes the import of Foo, another writes Foo: only one is made (the one whose
	// first edit comes first, here the removal at the top of the file); the other stays a finding.
	rules = yamlRules(t, `
rules:
  - id: DropFoo
    message: m
    match: { pattern: Foo.legacy() }
    fix: { replace: Bar.legacy(), removeImport: com.example.Foo }
  - id: UseFoo
    message: m
    match: { pattern: make() }
    fix: Foo.make()
`)
	_, fixed = autocorrect(t, rules, "", "import com.example.Foo\n\nfun f() = Foo.legacy()\nfun g() = make()\n")
	textEq(t, fixed, "fun f() = Bar.legacy()\nfun g() = make()\n")
	_, fixed = autocorrect(t, rules, "", "import com.example.Foo\n\nfun g() = make()\nfun f() = Foo.legacy()\n")
	textEq(t, fixed, "fun g() = make()\nfun f() = Bar.legacy()\n")
}

func TestRemoveImportKeepsConventionsAndEndOfFile(t *testing.T) {
	// Operators, delegates and destructuring are called without their name being written.
	rules := yamlRules(t, "rules:\n  - id: A\n    message: m\n    match: { pattern: old() }\n    fix: { replace: new(), removeImport: [com.example.ops.getValue, com.example.ops.component1, com.example.ops.plus] }\n")
	code := "import com.example.ops.component1\nimport com.example.ops.getValue\nimport com.example.ops.plus\n\nval x by old()\n"
	textEq(t, corrected(t, rules, "", code), strings.Replace(code, "old()", "new()", 1))
	// Adjacent imports at the end of a file without a final line break, removed by one fix or by
	// two.
	one := yamlRules(t, "rules:\n  - id: A\n    message: m\n    match: { kind: IMPORT_LIST }\n    fix: { removeImport: [com.example.a.A, com.example.b.B] }\n")
	two := yamlRules(t, "rules:\n  - id: A\n    message: m\n    match: { kind: IMPORT_LIST }\n    fix: { removeImport: com.example.a.A }\n"+
		"  - id: B\n    message: m\n    match: { kind: IMPORT_LIST }\n    fix: { removeImport: com.example.b.B }\n")
	for _, rules := range [][]CustomRule{one, two} {
		_, fixed := autocorrect(t, rules, "", "package com.example.app\n\nimport com.example.a.A\nimport com.example.b.B")
		textEq(t, fixed, "package com.example.app\n\n")
	}
}

func TestCompatibleFixes(t *testing.T) {
	a := &Issue{AddsImports: []string{"com.a.Foo"}}
	if compatibleFixes(a, &Issue{AddsImports: []string{"com.b.Foo"}}) || !compatibleFixes(a, &Issue{AddsImports: []string{"com.a.Foo", "com.b.Bar"}}) {
		t.Error("imports")
	}
	r := &Issue{RemovesImports: []string{"com.a.Foo"}}
	if compatibleFixes(r, &Issue{Edits: []Edit{{Replacement: "Foo.x()"}}}) || !compatibleFixes(r, &Issue{Edits: []Edit{{Replacement: "FooBar.x()"}}}) {
		t.Error("removed imports")
	}
}
