package lint

import (
	"os"
	"path/filepath"
	"testing"
)

// Fixes combined with the other custom rule features: extends, options, modules, ctx.file,
// comments and string parts.
func TestFixesWithOtherCustomRuleFeatures(t *testing.T) {
	// A pattern instance inherits the base's fix; its options override the base's defaults.
	rules := yamlRules(t, `
rules:
  - id: InjectClock
    message: m
    options: { clockName: clock }
    includes: ['**/main/**']
    match: { pattern: LocalDate.now() }
    fix: "LocalDate.now(${options.clockName})"
  - id: InjectTestClock
    extends: InjectClock
    includes: ['**/test/**']
    options: { clockName: testClock }
`)
	for path, want := range map[string]string{
		"/project/src/main/A.kt": "fun f() = LocalDate.now(clock)\n",
		"/project/src/test/A.kt": "fun f() = LocalDate.now(testClock)\n",
	} {
		e, err := NewEngine(nil, mustConfig(t, ""), "/project")
		if err != nil {
			t.Fatal(err)
		}
		if err := e.AddCustomRules(rules, mustConfig(t, "")); err != nil {
			t.Fatal(err)
		}
		e.Autocorrect = true
		issues, err := e.LintFiles([]Source{{Path: path, Text: []byte("fun f() = LocalDate.now()\n")}})
		if err != nil {
			t.Fatal(err)
		}
		var ptrs []*Issue
		for i := range issues {
			ptrs = append(ptrs, &issues[i])
		}
		textEq(t, string(ApplyEdits([]byte("fun f() = LocalDate.now()\n"), ptrs)), want)
	}

	// A script rule importing a module, reading ctx.file and fixing a comment and a string part;
	// an extends instance of it fixes too (its autoCorrect default is inherited).
	dir := t.TempDir()
	for name, text := range map[string]string{
		"lib/words.js": `export const banned = (s) => s.includes("TODO");`,
		"rule.js": `import { banned } from "./lib/words.js";
export default {
  id: "NoTodo",
  visit: {
    KT_FILE(node, ctx) {
      for (const c of ctx.file.comments) if (banned(c.text)) ctx.report(c, "todo in " + ctx.file.name, ctx.fix.delete(c));
    },
    STRING_TEMPLATE(node, ctx) {
      for (const p of node.stringParts) {
        if (p.literal === undefined || !banned(p.raw)) continue;
        const i = p.raw.indexOf("TODO");
        ctx.report(node, "todo", ctx.fix.replaceRange(p.offset(i), p.offset(i + 4), "DONE"));
      }
    },
  },
};
`,
		"ktrs-rules.yml": "scripts: ['rule.js']\nrules:\n  - id: NoTodoAgain\n    extends: NoTodo\n",
	} {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	scripts, err := LoadCustomRules(filepath.Join(dir, "ktrs-rules.yml"))
	if err != nil {
		t.Fatal(err)
	}
	code := "fun f() = \"é TODO later\" /* TODO */\n"
	for _, cfg := range []string{"custom:\n  NoTodoAgain:\n    active: false\n", "custom:\n  NoTodo:\n    active: false\n"} {
		issues, fixed := autocorrect(t, scripts, cfg, code)
		textEq(t, fixed, "fun f() = \"é DONE later\" \n")
		if len(issues) != 2 || !issues[0].AutoCorrected || !issues[1].AutoCorrected {
			t.Errorf("%s: %+v", cfg, issues)
		}
	}
}

// Metavariables bound by WS-4 predicates (argument values, default values) and WS-3 file
// predicates combine with fix templates.
func TestFixTemplatesWithDeclarationPredicates(t *testing.T) {
	rules := yamlRules(t, `
rules:
  - id: WrapFirstArgument
    message: m
    match:
      kind: CALL_EXPRESSION
      argument: { index: 0, value: { pattern: $X } }
      regex: '^log\('
      file: { name: '\.kt$' }
    fix: "log(checked($X))"
  - id: DefaultValue
    message: m
    match: { kind: VALUE_PARAMETER, defaultValue: { pattern: $D } }
    fix: { insertAfter: " /* default $D */" }
`)
	_, fixed := autocorrect(t, rules, "", "fun f(a: Int = 1) = log(a)\n")
	textEq(t, fixed, "fun f(a: Int = 1 /* default 1 */) = log(checked(a))\n")
	if _, err := ParseCustomRules("rules:\n  - id: A\n    message: m\n    match: { kind: FUN, child: { pattern: $X } }\n    fix: g($X)\n"); err == nil {
		t.Error("`child` binds nothing outside, its metavariables cannot be referenced")
	}
}

func mustConfig(t *testing.T, text string) *Config {
	t.Helper()
	cfg, err := ParseConfig(text)
	if err != nil {
		t.Fatal(err)
	}
	return cfg
}

// Two-phase rules with the other script features: modules imported by collect and finish,
// ctx.file and ctx.option in collect, extends instances with their own index, empty indexes.
func TestTwoPhaseWithModulesFileAndExtends(t *testing.T) {
	dir := t.TempDir()
	for name, text := range map[string]string{
		"lib/names.js": `import { camelToSnake } from "ktrs:std";
export const tableOf = (name) => camelToSnake(name);
export const describe = (e) => e.data.file + ":" + e.data.name;`,
		"rule.js": `import { tableOf, describe } from "./lib/names.js";
export default {
  id: "SameTable",
  collect: {
    OBJECT_DECLARATION(node, ctx) {
      if (!node.name.startsWith(ctx.option("prefix", "X"))) return;
      ctx.emit(tableOf(node.name), { name: node.name, file: ctx.file.name });
    },
  },
  finish(index, ctx) {
    for (const key of index.keys()) {
      const [first, ...rest] = index.get(key);
      for (const e of rest) ctx.reportAt(e, ctx.option("label", "dup") + " " + key + " of " + describe(first));
    }
  },
};`,
		"ktrs-rules.yml": "scripts: ['rule.js']\nrules:\n  - id: SameTableB\n    extends: SameTable\n    options: { prefix: B, label: again }\n",
	} {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	rules, err := LoadCustomRules(filepath.Join(dir, "ktrs-rules.yml"))
	if err != nil {
		t.Fatal(err)
	}
	cfg := mustConfig(t, "custom:\n  SameTable:\n    prefix: A\n")
	e, err := NewEngine(nil, cfg, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(rules, cfg); err != nil {
		t.Fatal(err)
	}
	issues, err := e.LintFiles([]Source{
		{Path: "/project/a/One.kt", Text: []byte("object AUsers\nobject BItems\n")},
		{Path: "/project/b/Two.kt", Text: []byte("object AUsers\nobject BItems\n")},
	})
	if err != nil {
		t.Fatal(err)
	}
	eq(t, renderIssues(issues), "1:1 SameTable dup a_users of One.kt:AUsers", "2:1 SameTableB again b_items of One.kt:BItems")
	// No file emits: finish runs over an empty index.
	issues, err = e.LintFiles([]Source{{Path: "/project/a/One.kt", Text: []byte("fun f() = 1\n")}})
	if err != nil || len(issues) != 0 {
		t.Errorf("%v %+v", err, issues)
	}
}
