package lint

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/syntax"
)

func renderIssues(issues []Issue) []string {
	slices.SortStableFunc(issues, func(a, b Issue) int {
		if a.Start != b.Start {
			return int(a.Start) - int(b.Start)
		}
		return strings.Compare(a.Rule, b.Rule)
	})
	out := []string{}
	for _, i := range issues {
		out = append(out, fmt.Sprintf("%d:%d %s %s", i.Line, i.Column, i.Rule, i.Message))
	}
	return out
}

func lintWithCustom(t *testing.T, rules []CustomRule, config, path, code string) []Issue {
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
	tree, err := syntax.ParseFile([]byte(code))
	if err != nil {
		t.Fatal(err)
	}
	issues, err := e.Lint(path, tree)
	if err != nil {
		t.Fatal(err)
	}
	return issues
}

func lintWithCustomErr(t *testing.T, rules []CustomRule, code string) error {
	t.Helper()
	cfg, _ := ParseConfig("")
	e, err := NewEngine(nil, cfg, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(rules, cfg); err != nil {
		t.Fatal(err)
	}
	tree, err := syntax.ParseFile([]byte(code))
	if err != nil {
		t.Fatal(err)
	}
	_, err = e.Lint("/project/src/Test.kt", tree)
	return err
}

func customSyntax(t *testing.T, rulesYAML, config, code string) []string {
	t.Helper()
	rules, err := ParseCustomRules(rulesYAML)
	if err != nil {
		t.Fatal(err)
	}
	return renderIssues(lintWithCustom(t, rules, config, "/project/src/Test.kt", code))
}

func TestCustomPatternRules(t *testing.T) {
	eq(t, customSyntax(t, `
rules:
  - id: NoThreadSleep
    message: "Thread.sleep($MS) blocks the thread"
    match:
      pattern: Thread.sleep($MS)
`, "", "fun f() {\n    Thread.sleep(100)\n    Other.sleep(1)\n}"), "2:5 NoThreadSleep Thread.sleep(100) blocks the thread")
	eq(t, customSyntax(t, `
rules:
  - id: NoSleepInSuspend
    message: blocking call in a suspend function
    match:
      pattern: Thread.sleep($$$)
      inside: { kind: FUN, modifier: suspend }
      not: { inside: { kind: LAMBDA_EXPRESSION } }
`, "", "suspend fun a() { Thread.sleep(1) }\nfun b() { Thread.sleep(1) }\nsuspend fun c() { run { Thread.sleep(1) } }"), "1:19 NoSleepInSuspend blocking call in a suspend function")
	eq(t, customSyntax(t, `
rules:
  - id: NoSecretLogging
    message: "do not log $MSG"
    match:
      any:
        - pattern: $LOGGER.info($MSG)
        - pattern: $LOGGER.warn($MSG)
      where:
        $LOGGER: { regex: "^log(ger)?$" }
        $MSG: { has: { kind: REFERENCE_EXPRESSION, regex: "(?i)password|token" } }
`, "", "fun f() {\n    log.info(\"x $password\")\n    log.warn(\"ok\")\n    other.info(token)\n    logger.warn(user.token)\n}"),
		"2:5 NoSecretLogging do not log \"x $password\"", "5:5 NoSecretLogging do not log user.token")
	eq(t, customSyntax(t, "rules:\n  - id: RepoSuffix\n    message: m\n    match: { kind: CLASS, name: 'Repository$' }\n", "", "class UserRepository\nclass RepositoryFactory\nclass Other"), "1:1 RepoSuffix m")
}

func TestCustomRulesFollowDetektSemantics(t *testing.T) {
	rulesYAML := `
ruleSet: project
rules:
  - id: NoPrintln
    message: no println
    severity: warning
    match: { pattern: println($$$) }
  - id: NoPrintlnInTests
    message: no println in tests
    excludes: ['**/src/**']
    match: { pattern: println($$$) }
`
	code := "fun f() {\n    println(1)\n}\n@Suppress(\"NoPrintln\")\nfun g() { println(2) }"
	rules, err := ParseCustomRules(rulesYAML)
	if err != nil {
		t.Fatal(err)
	}
	issues := lintWithCustom(t, rules, "", "/project/src/Test.kt", code)
	if len(issues) != 1 || issues[0].Severity != SeverityWarning || issues[0].RuleSet != "project" {
		t.Errorf("%+v", issues)
	}
	eq(t, customSyntax(t, rulesYAML, "project:\n  NoPrintln:\n    active: false\n", code))
	eq(t, customSyntax(t, rulesYAML, "project:\n  active: false\n", code))
}

func TestCustomRulesWithTypePredicatesNeedTypes(t *testing.T) {
	rulesYAML := "rules:\n  - id: NoNow\n    message: no now\n    match: { call: { callee: java.time.LocalDate.now } }\n"
	rules, err := ParseCustomRules(rulesYAML)
	if err != nil {
		t.Fatal(err)
	}
	if !rules[0].Meta.RequiresTypes {
		t.Error("requires types")
	}
	eq(t, customSyntax(t, rulesYAML, "", "fun f() = java.time.LocalDate.now()"))
}

// subtypeOf/notSubtypeOf matcher keys are type predicates: the rule needs types and does not
// match without them.
func TestCustomSubtypeOfMatcherNeedsTypes(t *testing.T) {
	for _, match := range []string{
		"{ kind: CLASS, subtypeOf: a.Base }",
		"{ kind: CLASS, notSubtypeOf: [a.Base, a.Other] }",
		"{ kind: FUN, inside: { kind: CLASS, subtypeOf: a.Base } }",
	} {
		rulesYAML := "rules:\n  - id: A\n    message: m\n    match: " + match + "\n"
		rules, err := ParseCustomRules(rulesYAML)
		if err != nil {
			t.Fatal(err)
		}
		if !rules[0].Meta.RequiresTypes {
			t.Errorf("%s: requires types", match)
		}
		eq(t, customSyntax(t, rulesYAML, "", "package a\nopen class Base\nclass C : Base() { fun f() {} }"))
	}
}

func TestInvalidCustomRules(t *testing.T) {
	for y, want := range map[string]string{
		"rules:\n  - id: A\n    message: m\n    match: { kind: NOPE }\n":                                                     "unknown node kind `NOPE`",
		"rules:\n  - id: A\n    message: m\n    match: { regex: x }\n":                                                       "cannot tell which nodes to visit",
		"rules:\n  - id: A\n    message: m\n    match: { pattern: 'f(' }\n":                                                  "does not parse",
		"rules:\n  - id: A\n    message: m\n    mtach: {}\n":                                                                 "unknown key `mtach`",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN }\n  - id: A\n    message: m\n    match: { kind: FUN }\n": "duplicate rule id",
		"rules:\n  - id: A\n    message: m\n    match: { call: { calee: x } }\n":                                             "unknown call predicate `calee`",
		"rules:\n  - id: A\n    message: m\n    match: { call: { receiver: implicitThis } }\n":                               "`receiver` must be explicit, implicit or none",
		"rules:\n  - id: A\n    message: m\n    match: { kind: CLASS, subtypeOf: { is: a.B } }\n":                            "`subtypeOf` must be a string or a list of strings",
	} {
		_, err := ParseCustomRules(y)
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%q: %v, want %q", y, err, want)
		}
	}
}

func patternFind(t *testing.T, code, pat string) []string {
	t.Helper()
	p, err := parsePattern(pat)
	if err != nil {
		t.Fatal(err)
	}
	tree, err := syntax.ParseFile([]byte(code))
	if err != nil {
		t.Fatal(err)
	}
	kind, ok := p.rootKind()
	if !ok {
		t.Fatal("no kind")
	}
	var out []string
	for n := syntax.NodeID(1); int(n) < tree.Len(); n++ {
		if tree.Kind(n) != kind {
			continue
		}
		env := &patternEnv{}
		if p.matches(tree, n, env) {
			s := tree.Str(n)
			for _, b := range env.single {
				s += fmt.Sprintf(" %s=%s", b.name, tree.Str(b.node))
			}
			for _, b := range env.multi {
				var parts []string
				for _, x := range b.nodes {
					parts = append(parts, tree.Str(x))
				}
				s += fmt.Sprintf(" %s=[%s]", b.name, strings.Join(parts, ", "))
			}
			out = append(out, s)
		}
	}
	return out
}

func TestPatterns(t *testing.T) {
	eq(t, patternFind(t, "fun f() { Thread.sleep(100); Thread.sleep(x + 1); Other.sleep(1) }", "Thread.sleep($MS)"), "Thread.sleep(100) MS=100", "Thread.sleep(x + 1) MS=x + 1")
	eq(t, patternFind(t, "fun f() { log(a); log(); log(a, b, c) }", "log($FIRST, $$$REST)"), "log(a) FIRST=a REST=[]", "log(a, b, c) FIRST=a REST=[b, c]")
	if n := len(patternFind(t, "fun f() { log(); log(1, 2) }", "log($$$)")); n != 2 {
		t.Errorf("log($$$): %d", n)
	}
	eq(t, patternFind(t, "fun f() { a == a; a == b }", "$X == $X"), "a == a X=a")
	if n := len(patternFind(t, "fun f() { foo( /* c */ 1 ,\n 2 ) }", "foo(1, 2)")); n != 1 {
		t.Errorf("trivia: %d", n)
	}
	if n := len(patternFind(t, "fun f() { r.call(timeout = 1) ; r.call(1) }", "$R.call(timeout = $T)")); n != 1 {
		t.Errorf("named: %d", n)
	}
	eq(t, patternFind(t, "class A { fun main() {} ; fun other() {} }", "fun main() {}"), "fun main() {}")
	eq(t, patternFind(t, "class A { fun main() {} ; fun other() {} }", "fun $NAME() {}"), "fun main() {} NAME=main", "fun other() {} NAME=other")
	for _, bad := range []string{"foo(", "a $ b"} {
		if _, err := parsePattern(bad); err == nil {
			t.Errorf("%q parsed", bad)
		}
	}
}

func writeScripts(t *testing.T, scripts ...[2]string) (string, []string) {
	t.Helper()
	dir := t.TempDir()
	var paths []string
	for _, s := range scripts {
		p := filepath.Join(dir, s[0])
		if err := os.WriteFile(p, []byte(s[1]), 0o644); err != nil {
			t.Fatal(err)
		}
		paths = append(paths, p)
	}
	return dir, paths
}

func scriptSyntax(t *testing.T, config, code string, scripts ...[2]string) []string {
	t.Helper()
	_, paths := writeScripts(t, scripts...)
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	return renderIssues(lintWithCustom(t, rules, config, "/project/src/Test.kt", code))
}

const noPrintlnJS = `
export default {
  id: "NoPrintln",
  description: "println is not allowed",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const callee = node.callee;
      if (callee && callee.text === "println" && !(ctx.options.allowedIn || []).some((n) => n === enclosingFunction(node))) {
        ctx.report(node, ` + "`no println: ${node.arguments.map((a) => a.text).join(\", \")}`" + `);
      }
    },
  },
};

function enclosingFunction(node) {
  for (let p = node.parent; p; p = p.parent) if (p.kind === "FUN") return p.name;
  return null;
}
`

func TestScriptRules(t *testing.T) {
	js := [2]string{"noPrintln.js", noPrintlnJS}
	code := "fun main() {\n    println(1, 2)\n}\nfun other() {\n    println(\"x\")\n}"
	eq(t, scriptSyntax(t, "", code, js), "2:5 NoPrintln no println: 1, 2", "5:5 NoPrintln no println: \"x\"")
	eq(t, scriptSyntax(t, "custom:\n  NoPrintln:\n    allowedIn: ['main']\n", code, js), "5:5 NoPrintln no println: \"x\"")
	eq(t, scriptSyntax(t, "custom:\n  NoPrintln:\n    active: false\n", code, js))
	eq(t, scriptSyntax(t, "", "@Suppress(\"NoPrintln\")\nfun main() {\n    println(1)\n}", js))
	ts := `
interface Ctx { report(node: unknown, message: string): void }
export default {
  id: "NoTodo",
  visit: {
    CALL_EXPRESSION(node: any, ctx: Ctx): void {
      const callee = node.callee as any;
      if (callee?.text === "TODO") ctx.report(node, "TODO left in code");
    },
  },
};
`
	eq(t, scriptSyntax(t, "", "fun f(): Int = TODO()", [2]string{"noTodo.ts", ts}), "1:16 NoTodo TODO left in code")
}

func TestScriptLoadErrors(t *testing.T) {
	_, paths := writeScripts(t, [2]string{"bad.js", "export default { id: \"Bad\", visit: { NOT_A_KIND() {} } };"})
	if _, err := loadScriptRules(paths, "custom"); err == nil || !strings.Contains(err.Error(), "unknown node kind `NOT_A_KIND`") {
		t.Errorf("%v", err)
	}
	_, paths = writeScripts(t, [2]string{"syntax.js", "export default {"})
	if _, err := loadScriptRules(paths, "custom"); err == nil {
		t.Error("syntax error accepted")
	}
}

// A script that throws, loops forever or passes forged handles fails the run with an error; the
// process does not panic or hang.
func TestScriptFailuresAreErrors(t *testing.T) {
	t.Setenv("KESTREL_SCRIPT_TIMEOUT", "300ms")
	for name, body := range map[string]string{
		"throws": `throw new Error("boom");`,
		"loops":  `for (;;) {}`,
		"forged": `__k.name(1e9);`,
	} {
		_, paths := writeScripts(t, [2]string{name + ".js", "export default { id: \"Bad\", requiresTypes: false, visit: { CALL_EXPRESSION(node, ctx) { " + body + " } } };"})
		rules, err := loadScriptRules(paths, "custom")
		if err != nil {
			t.Fatal(err)
		}
		err = lintWithCustomErr(t, rules, "fun f() = g()")
		if err == nil || !strings.Contains(err.Error(), "script rule Bad") {
			t.Errorf("%s: %v", name, err)
		}
	}
	_, paths := writeScripts(t, [2]string{"top.js", "for (;;) {}\nexport default { id: \"Top\", visit: { FUN() {} } };"})
	if _, err := loadScriptRules(paths, "custom"); err == nil || !strings.Contains(err.Error(), "timed out") {
		t.Errorf("endless module code: %v", err)
	}
}

// Module state does not leak from one file to the next: every file sees a fresh engine.
func TestScriptStateIsPerFile(t *testing.T) {
	_, paths := writeScripts(t, [2]string{"count.js", "let n = 0;\nexport default { id: \"Count\", visit: { CALL_EXPRESSION(node, ctx) { n++; ctx.report(node, String(n)); } } };"})
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	for range 3 {
		eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Test.kt", "fun f() = g()")), "1:11 Count 1")
	}
}

func TestScriptsListedInTheRulesFile(t *testing.T) {
	dir, _ := writeScripts(t, [2]string{"noPrintln.js", noPrintlnJS})
	f := filepath.Join(dir, CustomRulesFileName)
	if err := os.WriteFile(f, []byte("ruleSet: project\nscripts: ['*.js']\nrules:\n  - id: NoTodo\n    message: todo\n    match: { pattern: TODO() }\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	rules, err := LoadCustomRules(f)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, r := range rules {
		ids = append(ids, r.Meta.RuleSet+":"+r.Meta.ID)
	}
	eq(t, ids, "project:NoTodo", "project:NoPrintln")
}

const walkJS = `
export default {
  id: "Walk",
  visit: {
    KT_FILE(file, ctx) {
      const stack = [file];
      while (stack.length) {
        const n = stack.pop();
        stack.push(...n.children);
        if (n.kind === "STRING_TEMPLATE" || n.kind === "FUN") {
          ctx.report(n, ` + "`${n.kind} ${n.range} [${n.text}] ${n.children.map((c) => c.kind).join(\",\")} ${n.parent.kind}`" + `);
        }
      }
    },
  },
};
`

func TestScriptNodeStructureOfNonASCIIFiles(t *testing.T) {
	code := "// コメント 😀\nfun f() = \"日本😀語\" + \"x\"\n"
	eq(t, scriptSyntax(t, "", code, [2]string{"walk.js", walkJS}),
		"1:1 Walk FUN 0,52 [// コメント 😀\nfun f() = \"日本😀語\" + \"x\"] FUN_KEYWORD,IDENTIFIER,VALUE_PARAMETER_LIST,EQ,BINARY_EXPRESSION KT_FILE",
		"2:11 Walk STRING_TEMPLATE 31,46 [\"日本😀語\"] OPEN_QUOTE,LITERAL_STRING_TEMPLATE_ENTRY,CLOSING_QUOTE BINARY_EXPRESSION",
		"2:21 Walk STRING_TEMPLATE 49,52 [\"x\"] OPEN_QUOTE,LITERAL_STRING_TEMPLATE_ENTRY,CLOSING_QUOTE BINARY_EXPRESSION")
	_, paths := writeScripts(t, [2]string{"walk2.js", walkJS}, [2]string{"noPrintln2.js", noPrintlnJS})
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	cfg, _ := ParseConfig("")
	e, err := NewEngine(nil, cfg, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(rules, cfg); err != nil {
		t.Fatal(err)
	}
	first, _ := syntax.ParseFile([]byte(code))
	second, _ := syntax.ParseFile([]byte("fun g() {\n    println(\"é\")\n}\n"))
	firstIssues, err := e.Lint("/project/A.kt", first)
	if err != nil || len(firstIssues) != 3 {
		t.Errorf("first file: %d %v", len(firstIssues), err)
	}
	secondIssues, err := e.Lint("/project/B.kt", second)
	if err != nil {
		t.Fatal(err)
	}
	eq(t, renderIssues(secondIssues),
		"1:1 Walk FUN 0,29 [fun g() {\n    println(\"é\")\n}] FUN_KEYWORD,IDENTIFIER,VALUE_PARAMETER_LIST,BLOCK KT_FILE",
		"2:5 NoPrintln no println: \"é\"",
		"2:13 Walk STRING_TEMPLATE 22,26 [\"é\"] OPEN_QUOTE,LITERAL_STRING_TEMPLATE_ENTRY,CLOSING_QUOTE VALUE_ARGUMENT")
}

func TestScriptIncludesOnFileText(t *testing.T) {
	script := `
export default {
  id: "Includes",
  visit: {
    KT_FILE(file, ctx) {
      const text = file.text;
      const needles = ["fun", "ä", "日本", "😀", "\uD83D", "\uDE00", "x😀", "", "absent", "ä́", "fun main"];
      const results = needles.map((n) => {
        if (text.includes(n) !== text.indexOf(n) >= 0) ctx.report(file, ` + "`mismatch ${JSON.stringify(n)}`" + `);
        return text.includes(n);
      });
      if (text.includes("fun", 5) !== text.indexOf("fun", 5) >= 0) ctx.report(file, "mismatch with position");
      if (text.substring(1).includes("un") !== true) ctx.report(file, "mismatch on another string");
      let threw = false;
      try { text.includes(/fun/); } catch (e) { threw = e instanceof TypeError; }
      if (!threw) ctx.report(file, "regexp accepted");
      ctx.report(file, results.map((r) => (r ? 1 : 0)).join(""));
    },
  },
};
`
	eq(t, scriptSyntax(t, "", "// ä 日本 😀\nfun main() {}", [2]string{"includes.js", script}), "1:1 Includes 11111101001")
}

func TestStripTypeScript(t *testing.T) {
	s := func(src string) string {
		out, err := stripTypeScript(src)
		if err != nil {
			t.Fatal(err)
		}
		return strings.Join(strings.Fields(out), "")
	}
	for src, want := range map[string]string{
		"const x: number = 1;": "constx=1;",
		"function f(a: string, b?: Map<string, number[]>): boolean { return true }":                                "functionf(a,b){returntrue}",
		"const g = (n: Node, ctx: Ctx): void => { ctx.report(n) }":                                                 "constg=(n,ctx)=>{ctx.report(n)}",
		"const o = { a: 1, b: x ? y : z };":                                                                        "consto={a:1,b:x?y:z};",
		"visit: { CALL_EXPRESSION(node: Node, ctx: Ctx) { f(node) } }":                                             "visit:{CALL_EXPRESSION(node,ctx){f(node)}}",
		"import type { Rule } from \"kestrel\";\ninterface A { x: number }\ntype B = A | null;\nconst y = z as B;": "consty=z;",
		"function id<T>(x: T): T { return x! }":                                                                    "functionid(x){returnx}",
		"import { a as b } from \"m\";":                                                                            "import{aasb}from\"m\";",
	} {
		if got := s(src); got != want {
			t.Errorf("%q: %q, want %q", src, got, want)
		}
	}
	for _, bad := range []string{"enum E { A }", "@dec class A {}"} {
		if _, err := stripTypeScript(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestWriteCorrectedKeepsLinksAndModes(t *testing.T) {
	dir := t.TempDir()
	real := filepath.Join(dir, "Real.kt")
	if err := os.WriteFile(real, []byte("old"), 0o640); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(dir, "Link.kt")
	if err := os.Symlink(real, link); err != nil {
		t.Fatal(err)
	}
	if err := WriteCorrected(link, []byte("new")); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(real); string(b) != "new" {
		t.Errorf("target %q", b)
	}
	if fi, err := os.Lstat(link); err != nil || fi.Mode()&os.ModeSymlink == 0 {
		t.Errorf("link replaced: %v", err)
	}
	if fi, _ := os.Stat(real); fi.Mode().Perm() != 0o640 {
		t.Errorf("mode %v", fi.Mode())
	}
	entries, _ := os.ReadDir(dir)
	if len(entries) != 2 {
		t.Errorf("leftover files: %v", entries)
	}
	if err := WriteCorrected(dir, []byte("x")); err == nil {
		t.Error("a directory was rewritten")
	}
}

// `aliases` of a script rule are more @Suppress names, as a YAML rule's; any other unknown key
// of the default export is a load error naming the file, the rule and the key.
func TestScriptRuleExportKeys(t *testing.T) {
	rule := func(extra string) [2]string {
		return [2]string{"noPrintln.js", strings.Replace(noPrintlnJS, `id: "NoPrintln",`, `id: "NoPrintln", `+extra, 1)}
	}
	code := "@Suppress(\"PrintCall\")\nfun main() {\n    println(1)\n}\n@Suppress(\"Legacy\")\nfun other() {\n    println(2)\n}\nfun third() {\n    println(3)\n}"
	eq(t, scriptSyntax(t, "", code, rule(`aliases: ["PrintCall", "Legacy"],`)), "10:5 NoPrintln no println: 3")
	eq(t, scriptSyntax(t, "", code, rule(`aliases: "PrintCall",`)), "7:5 NoPrintln no println: 2", "10:5 NoPrintln no println: 3")
	eq(t, scriptSyntax(t, "", code, rule(``)), "3:5 NoPrintln no println: 1", "7:5 NoPrintln no println: 2", "10:5 NoPrintln no println: 3")
	// detekt.yml's aliases replace the rule's own.
	eq(t, scriptSyntax(t, "custom:\n  NoPrintln:\n    aliases: ['Legacy']\n", code, rule(`aliases: ["PrintCall"],`)), "3:5 NoPrintln no println: 1", "10:5 NoPrintln no println: 3")
	for _, c := range []struct{ extra, want string }{
		{`alias: ["PrintCall"],`, "rule `NoPrintln`: unknown key `alias` in the default export (allowed: id, description, requiresTypes, active, severity, aliases, visit, collect, finish)"},
		{`aliases: 1,`, "rule `NoPrintln`: `aliases`: must be a string or an array of strings"},
		{`aliases: ["A", 2],`, "rule `NoPrintln`: `aliases`: 2: not a rule name"},
		{`aliases: [""],`, "rule `NoPrintln`: `aliases`: : not a rule name"},
	} {
		_, paths := writeScripts(t, rule(c.extra))
		_, err := loadScriptRules(paths, "custom")
		if err == nil || !strings.Contains(err.Error(), c.want) || !strings.Contains(err.Error(), "noPrintln.js") {
			t.Errorf("%s: error %v, want %q naming the file", c.extra, err, c.want)
		}
	}
}
