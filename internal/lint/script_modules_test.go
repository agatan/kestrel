package lint

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

// writeTree writes files (slash paths relative to a new directory) and returns the directory.
func writeTree(t *testing.T, files map[string]string) string {
	t.Helper()
	dir := t.TempDir()
	for name, text := range files {
		p := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	return dir
}

func ruleIDs(rules []CustomRule) []string {
	var ids []string
	for _, r := range rules {
		ids = append(ids, r.Meta.ID)
	}
	return ids
}

// The table-DSL helper shared by rules: the columns of an `object X : Table(...)`.
const tableLibJS = `
import { snakeToCamel } from "kestrel:std";

export function isTable(node) {
  return node.supertypes.some((s) => s.shortName === "Table");
}

/** [{ property, column, node }] for each ` + "`val p = type(\"column\", ...)`" + ` of the table body. */
export function tableColumns(node) {
  const body = node.body;
  if (!body) return [];
  return body.children.filter((p) => p.kind === "PROPERTY").flatMap((p) => {
    const init = p.initializer;
    const column = init && init.kind === "CALL_EXPRESSION" ? init.argument("name", 0)?.stringValue : null;
    return column == null ? [] : [{ property: p.name, column, expected: snakeToCamel(column), node: p }];
  });
}

export default { note: "a lib's default export is not a rule" };
`

const columnNamesJS = `
import { isTable, tableColumns } from "./lib/table.js";

export default {
  id: "ColumnNames",
  visit: {
    OBJECT_DECLARATION(node, ctx) {
      if (!isTable(node)) return;
      for (const c of tableColumns(node)) {
        if (c.property !== c.expected) ctx.report(c.node, ` + "`expected \\`${c.expected}\\``" + `);
      }
    },
  },
};
`

// A user-visible string scanner in TypeScript, imported with a .js specifier.
const messagesLibTS = `
export interface Hit { text: string; offset: number }

/** The forbidden texts in the literal parts of a string template, with source offsets. */
export function forbiddenIn(node: any, forbidden: string[]): Hit[] {
  const out: Hit[] = [];
  for (const part of node.stringParts ?? []) {
    if (part.literal === undefined) continue;
    for (const f of forbidden) {
      const i = part.raw.indexOf(f);
      if (i >= 0) out.push({ text: f, offset: part.offset(i) });
    }
  }
  return out;
}
`

const userMessagesJS = `
import * as messages from "./lib/messages.js";

export default {
  id: "UserMessages",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      if (node.callee?.text !== "verify") return;
      const lambda = node.trailingLambda;
      const last = lambda?.body?.children.at(-1);
      if (!last || last.kind !== "STRING_TEMPLATE") return;
      for (const hit of messages.forbiddenIn(last, ctx.option("forbidden", ["!"]))) {
        ctx.report(last, ` + "`\"${hit.text}\" not allowed (offset ${hit.offset})`" + `);
      }
    },
  },
};
`

// A library next to the rules, without a default export: not a rule.
const helpersJS = `export const unused = 1;`

func TestScriptModulesSharedHelpers(t *testing.T) {
	dir := writeTree(t, map[string]string{
		"kestrel-rules.yml":      "scripts: ['rules/*.js', 'rules/lib/*.js']\nlib: ['rules/lib']\n",
		"rules/ColumnNames.js":   columnNamesJS,
		"rules/UserMessages.js":  userMessagesJS,
		"rules/helpers.js":       helpersJS,
		"rules/lib/table.js":     tableLibJS,
		"rules/lib/messages.ts":  messagesLibTS,
		"rules/lib/notARule.js":  `export default { id: "NotARule", visit: { FUN() {} } };`,
		"elsewhere/unrelated.js": `export default {};`,
	})
	dir, err := filepath.EvalSymlinks(dir) // module paths are symlink-resolved
	if err != nil {
		t.Fatal(err)
	}
	rules, err := LoadCustomRules(filepath.Join(dir, CustomRulesFileName))
	if err != nil {
		t.Fatal(err)
	}
	eq(t, ruleIDs(rules), "ColumnNames", "UserMessages")

	table := `package com.example.db
object Users : Table("users") {
    val id = uuid("id")
    val displayName = varchar("display_name", 100)
    val created = timestamp("created_at")
}
object NotATable {
    val created = timestamp("created_at")
}
`
	eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Users.kt", table)), "5:5 ColumnNames expected `createdAt`")

	order := `package com.example.order
fun place(o: Order) {
    verify(o.items.isNotEmpty()) { "Something went wrong!" }
    verify(o.total > 0) { "Enter an amount of 1 or more." }
}
`
	// The offsets map back to the source (for sub-range reports).
	eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Order.kt", order)),
		fmt.Sprintf(`3:36 UserMessages "!" not allowed (offset %d)`, strings.Index(order, `!"`)))
	eq(t, renderIssues(lintWithCustom(t, rules, "custom:\n  UserMessages:\n    forbidden: 'amount, wrong'\n", "/project/src/Order.kt", order)),
		fmt.Sprintf(`3:36 UserMessages "wrong" not allowed (offset %d)`, strings.Index(order, "wrong")),
		fmt.Sprintf(`4:27 UserMessages "amount" not allowed (offset %d)`, strings.Index(order, "amount")))

	inputs, err := CustomRuleInputFiles(filepath.Join(dir, CustomRulesFileName))
	if err != nil {
		t.Fatal(err)
	}
	var rel []string
	for _, f := range inputs {
		r, err := filepath.Rel(dir, f)
		if err != nil {
			t.Fatal(err)
		}
		rel = append(rel, filepath.ToSlash(r))
	}
	slices.Sort(rel)
	eq(t, rel, "kestrel-rules.yml", "rules/ColumnNames.js", "rules/UserMessages.js", "rules/helpers.js", "rules/lib/messages.ts", "rules/lib/table.js")
}

func TestScriptModuleSyntax(t *testing.T) {
	dir := writeTree(t, map[string]string{
		"lib/counter.js": `
globalThis.evaluations = (globalThis.evaluations || 0) + 1;
export let calls = 0;
export function count() { return ++calls; }
export const a = 1, b = [1, 2].map((x) => x * 2), c = "c";
`,
		"lib/names.js": `
const hidden = "h";
function named() { return "named"; }
export { hidden as shown, named };
export default function main() { return "main"; }
`,
		"lib/index.js": `
export * from "./counter.js";
export { shown, default as mainOfNames } from "./names.js";
export * as names from "./names.js";
`,
		"lib/value.js": `const v = 42; export { v as default };`,
		"a.js": `
import { count, calls, evaluations as _unused } from "./lib/index.js";
export default { id: "A", visit: { KT_FILE(f, ctx) { count(); ctx.report(f, "A " + globalThis.evaluations); } } };
`,
		"b.js": `
import * as lib from "./lib/index.js";
import value, { b, c as see } from "./lib/value.js";
export default {
  id: "B",
  visit: {
    KT_FILE(f, ctx) {
      lib.count();
      ctx.report(f, ["B", globalThis.evaluations, lib.calls, lib.a, lib.b.join("+"), lib.shown, lib.mainOfNames(), lib.names.named(), Object.keys(lib).sort().join(",")].join(" "));
    },
  },
};
`,
	})
	_ = dir
	// b.js imports names value.js does not export.
	_, err := loadScriptRules([]string{filepath.Join(dir, "b.js")}, "custom")
	if err == nil || !strings.Contains(err.Error(), "import `./lib/value.js`: the module has no export `b`") {
		t.Errorf("unknown named import: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, "b.js"), []byte(strings.Replace(mustRead(t, filepath.Join(dir, "b.js")), "import value, { b, c as see }", "import value", 1)), 0o644); err != nil {
		t.Fatal(err)
	}
	_, err = loadScriptRules([]string{filepath.Join(dir, "a.js")}, "custom")
	if err == nil || !strings.Contains(err.Error(), "has no export `evaluations`") {
		t.Errorf("unknown named import through export *: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, "a.js"), []byte(strings.Replace(mustRead(t, filepath.Join(dir, "a.js")), ", evaluations as _unused", "", 1)), 0o644); err != nil {
		t.Fatal(err)
	}
	rules, err := loadScriptRules([]string{filepath.Join(dir, "a.js"), filepath.Join(dir, "b.js")}, "custom")
	if err != nil {
		t.Fatal(err)
	}
	// The library runs once per engine (once per file) and its state is shared by both rules.
	for range 2 {
		eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Test.kt", "fun f() {}")),
			"1:1 A A 1",
			"1:1 B B 1 2 1 2+4 h main named a,b,c,calls,count,mainOfNames,names,shown")
	}
}

func mustRead(t *testing.T, p string) string {
	t.Helper()
	b, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestScriptModuleLoadErrors(t *testing.T) {
	rule := func(imports string) string {
		return imports + "\nexport default { id: \"R\", visit: { FUN() {} } };\n"
	}
	for name, c := range map[string]struct {
		files map[string]string
		entry string
		want  []string
	}{
		"cycle": {
			files: map[string]string{"rules/r.js": rule(`import { a } from "./a.js";`), "rules/a.js": `import { b } from "./b.js"; export const a = 1;`, "rules/b.js": `import { a } from "./a.js"; export const b = 2;`},
			want:  []string{"b.js: import `./a.js`: import cycle ", "a.js -> ", "b.js -> ", "a.js"},
		},
		"self import": {
			files: map[string]string{"rules/r.js": rule(`import "./r.js";`)},
			want:  []string{"r.js: import `./r.js`: import cycle "},
		},
		"bare specifier": {
			files: map[string]string{"rules/r.js": rule(`import _ from "lodash";`)},
			want:  []string{"r.js: import `lodash`: bare specifiers are not supported"},
		},
		"node builtin": {
			files: map[string]string{"rules/r.js": rule(`import { readFileSync } from "node:fs";`)},
			want:  []string{"r.js: import `node:fs`: bare specifiers are not supported"},
		},
		"absolute path": {
			files: map[string]string{"rules/r.js": rule(`import "/etc/hosts";`)},
			want:  []string{"r.js: import `/etc/hosts`: bare specifiers are not supported"},
		},
		"outside the rules directory": {
			files: map[string]string{"rules/r.js": rule(`import { x } from "../outside.js";`), "outside.js": "export const x = 1;"},
			want:  []string{"r.js: import `../outside.js`: ", "outside.js is outside the rules directories"},
		},
		"missing module": {
			files: map[string]string{"rules/r.js": rule(`import { x } from "./lib/missing.js";`)},
			want:  []string{"r.js: import `./lib/missing.js`: module not found: ", "missing.js"},
		},
		"error in a library": {
			files: map[string]string{"rules/r.js": rule(`import { x } from "./lib.js";`), "rules/lib.js": `export const x = 1; throw new Error("lib broke");`},
			want:  []string{"r.js: ", "lib.js: lib broke"},
		},
		"destructured export": {
			files: map[string]string{"rules/r.js": rule(`export const { a } = { a: 1 };`)},
			want:  []string{"destructuring in `export const` is not supported"},
		},
		"duplicate export": {
			files: map[string]string{"rules/r.js": rule(`const a = 1; export { a, a };`)},
			want:  []string{"duplicate export `a`"},
		},
	} {
		dir := writeTree(t, c.files)
		_, err := loadScriptRules([]string{filepath.Join(dir, "rules", "r.js")}, "custom", filepath.Join(dir, "rules"))
		if err == nil {
			t.Errorf("%s: loaded", name)
			continue
		}
		for _, w := range c.want {
			if !strings.Contains(err.Error(), w) {
				t.Errorf("%s: %q does not contain %q", name, err, w)
			}
		}
	}

	// A symlink inside the rules directory to a file outside of it escapes the directory too.
	dir := writeTree(t, map[string]string{"rules/r.js": rule(`import { x } from "./link.js";`), "outside.js": "export const x = 1;"})
	if err := os.Symlink(filepath.Join(dir, "outside.js"), filepath.Join(dir, "rules", "link.js")); err != nil {
		t.Fatal(err)
	}
	if _, err := loadScriptRules([]string{filepath.Join(dir, "rules", "r.js")}, "custom"); err == nil || !strings.Contains(err.Error(), "is outside the rules directories") {
		t.Errorf("symlink: %v", err)
	}

	// A library given directly as --rules is an error, not a silent no-op.
	dir = writeTree(t, map[string]string{"lib.js": helpersJS})
	if _, err := LoadCustomRules(filepath.Join(dir, "lib.js")); err == nil || !strings.Contains(err.Error(), "no `export default` rule") {
		t.Errorf("library as --rules: %v", err)
	}
	// The rules file names the cycle too (CustomRuleInputFiles reads the graph for the cache).
	dir = writeTree(t, map[string]string{"kestrel-rules.yml": "scripts: ['*.js']\n", "a.js": `import "./b.js";`, "b.js": `import "./a.js";`})
	for _, f := range []func(string) error{
		func(p string) error { _, err := LoadCustomRules(p); return err },
		func(p string) error { _, err := CustomRuleInputFiles(p); return err },
	} {
		if err := f(filepath.Join(dir, CustomRulesFileName)); err == nil || !strings.Contains(err.Error(), "import cycle") {
			t.Errorf("cycle in rules file: %v", err)
		}
	}
	dir = writeTree(t, map[string]string{"kestrel-rules.yml": "scripts: ['*.js']\nlib: ['missing']\n", "a.js": helpersJS})
	if _, err := LoadCustomRules(filepath.Join(dir, CustomRulesFileName)); err == nil || !strings.Contains(err.Error(), "lib directory") {
		t.Errorf("missing lib directory: %v", err)
	}
}

func TestScriptStd(t *testing.T) {
	js := `
import { camelToSnake, snakeToCamel, isScreamingSnake, isCamel } from "kestrel:std";
import * as std from "kestrel:std";
export default {
  id: "Std",
  visit: {
    KT_FILE(f, ctx) {
      const out = [
        ["displayName", "createdAt", "parseHTTPResponse", "id", "address2Line", "URL"].map(camelToSnake),
        ["created_at", "display_name", "USER_ID", "id", "_private_x", "a__b"].map(snakeToCamel),
        ["MAX_SIZE", "A1", "Max_Size", "MAX__SIZE", "_A", "maxSize"].map(isScreamingSnake),
        ["displayName", "id", "DisplayName", "display_name", "x1"].map(isCamel),
        [Object.keys(std).sort().join("|")],
      ];
      ctx.report(f, out.map((r) => r.join(",")).join(" / "));
    },
  },
};
`
	eq(t, scriptSyntax(t, "", "fun f() {}", [2]string{"std.js", js}),
		"1:1 Std display_name,created_at,parse_http_response,id,address2_line,url / createdAt,displayName,userId,id,_privateX,aB / true,true,false,false,false,false / true,true,false,false,true / camelToSnake|isCamel|isScreamingSnake|snakeToCamel")
}

const nodeHelpersJS = `
const show = (n) => (n === null ? "null" : n === undefined ? "undefined" : n.kind + "[" + n.text + "]");
const args = (as) => "[" + as.map((a) => (a.name ?? "_") + "=" + a.expr.text + (a.spread ? "*" : "")).join(" ") + "]";
export default {
  id: "Helpers",
  visit: {
    STRING_TEMPLATE(n, ctx) {
      const parts = n.stringParts.map((p) => (p.expr !== undefined ? "expr:" + show(p.expr) : "lit:" + JSON.stringify(p.literal) + "/" + JSON.stringify(p.raw)) + "@" + p.range);
      ctx.report(n, "string " + JSON.stringify(n.stringValue) + " " + parts.join(" "));
    },
    CALL_EXPRESSION(n, ctx) {
      ctx.report(n, "call " + args(n.valueArguments) + " lambda=" + show(n.trailingLambda) +
        " a0=" + show(n.argument(0)) + " a1=" + show(n.argument(1)) + " a9=" + show(n.argument(9)) + " b=" + show(n.argument("b")) +
        " sep=" + show(n.argument("separator", 0)) + " last=" + show(n.argument(n.valueArguments.length)));
    },
    FUN(n, ctx) {
      ctx.report(n, "fun " + n.name + " mods=" + n.modifiers + " type=" + show(n.typeReference) + " body=" + show(n.body) + " expr=" + n.isExpressionBody +
        " anns=" + n.annotations.map((a) => a.shortName + "|" + a.name + "|" + a.useSiteTarget + "|" + args(a.arguments)).join(";"));
    },
    VALUE_PARAMETER(n, ctx) {
      ctx.report(n, "param " + n.name + " mods=" + n.modifiers + " type=" + show(n.typeReference) + " default=" + show(n.defaultValue) +
        " anns=" + n.annotations.map((a) => a.useSiteTarget + ":" + a.shortName).join(";"));
    },
    PROPERTY(n, ctx) {
      ctx.report(n, "property " + n.name + " type=" + show(n.typeReference) + " init=" + show(n.initializer) + " default=" + show(n.defaultValue));
    },
    PROPERTY_ACCESSOR(n, ctx) { ctx.report(n, "accessor body=" + show(n.body) + " expr=" + n.isExpressionBody); },
    CLASS(n, ctx) {
      ctx.report(n, "class " + n.name + " mods=" + n.modifiers + " body=" + (n.body?.kind ?? null) + " supertypes=" +
        n.supertypes.map((s) => s.text + "|" + s.name + "|" + s.shortName + "|" + s.isCall + "|" + args(s.arguments) + "|" + show(s.delegate)).join(";"));
    },
    FOR(n, ctx) { ctx.report(n, "for body=" + show(n.body)); },
    TYPEALIAS(n, ctx) { ctx.report(n, "typealias type=" + show(n.typeReference) + " body=" + show(n.body)); },
    KT_FILE(n, ctx) {
      ctx.report(n, "options " + JSON.stringify([ctx.option("list", ["d"]), ctx.option("csv", []), ctx.option("missing", 7), ctx.option("map", {}), ctx.option("n", 0), ctx.option("toString", "unset"), ctx.option("hasOwnProperty", 1)]));
    },
  },
};
`

func TestScriptNodeHelpers(t *testing.T) {
	code := `@Target(AnnotationTarget.FUNCTION)
@com.example.Marker<Int>(level = 2, "x")
private inline fun String.f(x: Int = 1, @field:[A B] vararg ys: String): Int = g(x, b = *ys, "a\n\u0041\$$x${x + 1}") { it }
class C<T>(private val p: Int) : Base("x"), I by impl, J {
    val q: Long get() = 1
    val r = 2
    fun h() { for (i in 0..1) print(i) }
}
typealias S = String
`
	config := "custom:\n  Helpers:\n    list: ['a', 'b']\n    csv: 'x, y,'\n    map: { k: 1 }\n    n: 5\n"
	eq(t, scriptSyntax(t, config, code, [2]string{"helpers.js", nodeHelpersJS}),
		`1:1 Helpers fun f mods=private,inline type=TYPE_REFERENCE[Int] body=CALL_EXPRESSION[g(x, b = *ys, "a\n\u0041\$$x${x + 1}") { it }] expr=true anns=Target|Target|null|[_=AnnotationTarget.FUNCTION];Marker|com.example.Marker|null|[level=2 _="x"]`,
		`1:1 Helpers options [["a","b"],["x","y"],7,{"k":1},5,"unset",1]`,
		`2:37 Helpers string "x" lit:"x"/"x"@72,73`,
		`3:29 Helpers param x mods= type=TYPE_REFERENCE[Int] default=INTEGER_CONSTANT[1] anns=`,
		`3:41 Helpers param ys mods=vararg type=TYPE_REFERENCE[String] default=null anns=field:A;field:B`,
		`3:80 Helpers call [_=x b=ys* _="a\n\u0041\$$x${x + 1}"] lambda=LAMBDA_EXPRESSION[{ it }] a0=REFERENCE_EXPRESSION[x] a1=REFERENCE_EXPRESSION[ys] a9=null b=REFERENCE_EXPRESSION[ys] sep=REFERENCE_EXPRESSION[x] last=LAMBDA_EXPRESSION[{ it }]`,
		`3:94 Helpers string null lit:"a"/"a"@170,171 lit:"\n"/"\\n"@171,173 lit:"A"/"\\u0041"@173,179 lit:"$"/"\\$"@179,181 expr:REFERENCE_EXPRESSION[x]@181,183 expr:BINARY_EXPRESSION[x + 1]@183,191`,
		`4:1 Helpers class C mods= body=CLASS_BODY supertypes=Base|Base|Base|true|[_="x"]|null;I|I|I|false|[]|REFERENCE_EXPRESSION[impl];J|J|J|false|[]|null`,
		`4:12 Helpers param p mods=private type=TYPE_REFERENCE[Int] default=null anns=`,
		`4:39 Helpers string "x" lit:"x"/"x"@240,241`,
		`5:5 Helpers property q type=TYPE_REFERENCE[Long] init=null default=null`,
		`5:17 Helpers accessor body=INTEGER_CONSTANT[1] expr=true`,
		`6:5 Helpers property r type=null init=INTEGER_CONSTANT[2] default=null`,
		`7:5 Helpers fun h mods= type=null body=BLOCK[{ for (i in 0..1) print(i) }] expr=false anns=`,
		`7:15 Helpers for body=CALL_EXPRESSION[print(i)]`,
		`7:20 Helpers param i mods= type=null default=null anns=`,
		`7:31 Helpers call [_=i] lambda=null a0=REFERENCE_EXPRESSION[i] a1=null a9=null b=null sep=REFERENCE_EXPRESSION[i] last=null`,
		`9:1 Helpers typealias type=TYPE_REFERENCE[String] body=null`)
}

// Offsets of literal parts are UTF-8 byte offsets in the file, also after non-ASCII text.
func TestScriptStringPartsNonASCIIOffsets(t *testing.T) {
	dir := writeTree(t, map[string]string{
		"kestrel-rules.yml":     "scripts: ['rules/*.js']\n",
		"rules/UserMessages.js": userMessagesJS,
		"rules/lib/messages.ts": messagesLibTS,
	})
	rules, err := LoadCustomRules(filepath.Join(dir, CustomRulesFileName))
	if err != nil {
		t.Fatal(err)
	}
	code := "// 注文 😀\nfun place(o: Order) {\n    verify(o.ok) { \"注文😀に失敗\\n$o!\" }\n}\n"
	excl := strings.Index(code, "!")
	if got := code[excl : excl+1]; got != "!" {
		t.Fatalf("%q", got)
	}
	eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Order.kt", code)),
		fmt.Sprintf(`3:20 UserMessages "!" not allowed (offset %d)`, excl))
	eq(t, renderIssues(lintWithCustom(t, rules, "custom:\n  UserMessages:\n    forbidden: 'に失敗'\n", "/project/src/Order.kt", code)),
		fmt.Sprintf(`3:20 UserMessages "に失敗" not allowed (offset %d)`, strings.Index(code, "に失敗")))
}

// Truncated or malformed module syntax is a parse error, never a panic.
func TestModuleSyntaxErrorsDoNotPanic(t *testing.T) {
	for _, src := range []string{"import", "import x", "import x from", "import {", "import { a as", "import * as", "import * as ns from",
		"export", "export {", "export { a", "export * from", "export * as", "export const", "export function", "export default",
		"import x\n", "export { a } from"} {
		if _, err := parseModuleSyntax(src); err == nil && src != "export default" {
			t.Errorf("%q parsed", src)
		}
	}
}

// Regular expression literals are single tokens: quotes, slashes and keywords inside them do
// not derail module rewriting or type stripping.
func TestScriptRegexLiterals(t *testing.T) {
	lib := `
const quote = /["'` + "`" + `]import x from "y"/g;
const slash = /a\/b[/"]c/;
const div = 10 / 2 / 5;
export function matches(s) { return quote.test(s) || slash.test(s); }
export const ratio = div;
`
	libTS := `
const re: RegExp = /^export: (as|satisfies) "x"$/;
export function isExport(s: string): boolean { return re.test(s as string); }
`
	rule := `
import { matches, ratio } from "./lib.js";
import { isExport } from "./lib2.ts";
export default {
  id: "Regex",
  visit: { KT_FILE(f, ctx) { ctx.report(f, [matches('"import x from "y"'), matches("a/b/c"), ratio, isExport('export: as "x"'), isExport("no")].join(" ")); } },
};
`
	dir := writeTree(t, map[string]string{"lib.js": lib, "lib2.ts": libTS, "rule.js": rule})
	rules, err := loadScriptRules([]string{filepath.Join(dir, "rule.js")}, "custom")
	if err != nil {
		t.Fatal(err)
	}
	eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Test.kt", "fun f() {}")), "1:1 Regex true true 1 true false")
}

// A module reached through a symlink alias is the same module as its target: evaluated once,
// listed once.
func TestScriptModuleSymlinkAliases(t *testing.T) {
	dir := writeTree(t, map[string]string{
		"rules/lib/counter.js": "globalThis.evals = (globalThis.evals || 0) + 1;\nexport const n = 1;",
		"rules/a.js":           "import { n } from \"./lib/counter.js\";\nimport { n as m } from \"./alias.js\";\nexport default { id: \"A\", visit: { KT_FILE(f, ctx) { ctx.report(f, String(globalThis.evals)); } } };",
		"kestrel-rules.yml":    "scripts: ['rules/*.js']\n",
	})
	if err := os.Symlink(filepath.Join(dir, "rules", "lib", "counter.js"), filepath.Join(dir, "rules", "alias.js")); err != nil {
		t.Fatal(err)
	}
	rules, err := LoadCustomRules(filepath.Join(dir, CustomRulesFileName))
	if err != nil {
		t.Fatal(err)
	}
	eq(t, ruleIDs(rules), "A")
	eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/Test.kt", "fun f() {}")), "1:1 A 1")
	inputs, err := CustomRuleInputFiles(filepath.Join(dir, CustomRulesFileName))
	if err != nil {
		t.Fatal(err)
	}
	if n := len(inputs); n != 3 {
		t.Errorf("inputs %v", inputs)
	}
}

// The cache inputs cover every module the loader accepts, also for scripts listed outside the
// rules file's directory that import helpers next to them.
func TestCustomRuleInputFilesFollowTheLoader(t *testing.T) {
	dir := writeTree(t, map[string]string{
		"config/kestrel-rules.yml": "scripts: ['../shared/*.js']\n",
		"shared/Rule.js":           "import { x } from \"./helpers/x.js\";\nexport default { id: \"R\", visit: { KT_FILE(f, ctx) { ctx.report(f, x); } } };",
		"shared/helpers/x.js":      "export const x = \"x\";",
		"shared/helpers/unused.js": "export const y = 1;",
	})
	f := filepath.Join(dir, "config", CustomRulesFileName)
	rules, err := LoadCustomRules(f)
	if err != nil {
		t.Fatal(err)
	}
	eq(t, ruleIDs(rules), "R")
	inputs, err := CustomRuleInputFiles(f)
	if err != nil {
		t.Fatal(err)
	}
	real, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	var rel []string
	for _, in := range inputs[1:] {
		r, err := filepath.Rel(real, in)
		if err != nil {
			t.Fatal(err)
		}
		rel = append(rel, filepath.ToSlash(r))
	}
	eq(t, rel, "shared/Rule.js", "shared/helpers/x.js")
}
