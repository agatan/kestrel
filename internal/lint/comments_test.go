package lint

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// customSyntaxAt is customSyntax on a file at path.
func customSyntaxAt(t *testing.T, rulesYAML, config, path, code string) []string {
	t.Helper()
	rules, err := ParseCustomRules(rulesYAML)
	if err != nil {
		t.Fatal(err)
	}
	return renderIssues(lintWithCustom(t, rules, config, path, code))
}

func scriptSyntaxAt(t *testing.T, config, path, code string, scripts ...[2]string) []string {
	t.Helper()
	_, paths := writeScripts(t, scripts...)
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	return renderIssues(lintWithCustom(t, rules, config, path, code))
}

const ordersKt = `package com.example.db

object Orders : Table("orders") {
    // Keep the order when the customer is deleted: required for accounting history.
    val customerId = reference("customer_id", Customers, onDelete = ReferenceOption.SET_NULL) // ok
    val couponId = reference("coupon_id", Coupons, onDelete = ReferenceOption.SET_NULL)       // finding
}
`

// Synthetic case 1: a declaration with a non-default FK option must carry a reason comment.
func TestCommentReasonRequired(t *testing.T) {
	eq(t, customSyntax(t, `
rules:
  - id: FkNeedsReason
    message: a non-default onDelete needs a reason comment
    match:
      kind: PROPERTY
      has: { pattern: ReferenceOption.SET_NULL }
      not: { comment: { position: leading } }
`, "", ordersKt), "6:5 FkNeedsReason a non-default onDelete needs a reason comment")
	js := `export default { id: "FkNeedsReason", visit: { PROPERTY(node, ctx) {
  if (!node.text.includes("ReferenceOption.SET_NULL")) return;
  if (node.comments.leading.length === 0) ctx.report(node, "reason needed for " + node.name);
} } };`
	eq(t, scriptSyntax(t, "", ordersKt, [2]string{"fk.js", js}), "6:5 FkNeedsReason reason needed for couponId")
	// A comment that only trails the previous line, or is separated by a blank line, is not
	// leading; maxBlankLines widens the window.
	code := "class A {\n    val a = 1 // a\n    val b = 2\n    // c\n\n    val c = 3\n}\n"
	rules := "rules:\n  - id: NoComment\n    message: m\n    match: { kind: PROPERTY, not: { comment: { position: leading%s } } }\n"
	eq(t, customSyntax(t, strings.Replace(rules, "%s", "", 1), "", code), "2:5 NoComment m", "3:5 NoComment m", "6:5 NoComment m")
	eq(t, customSyntax(t, strings.Replace(rules, "%s", ", maxBlankLines: 1", 1), "", code), "2:5 NoComment m", "3:5 NoComment m")
	eq(t, customSyntax(t, "rules:\n  - id: Trailing\n    message: m\n    match: { kind: PROPERTY, comment: { regex: '^a$', position: trailing } }\n", "", code), "2:5 Trailing m")
	eq(t, customSyntax(t, "rules:\n  - id: Any\n    message: m\n    match: { kind: PROPERTY, comment: '^[ac]$' }\n", "", code), "2:5 Any m")
	window := `export default { id: "Window", visit: { PROPERTY(node, ctx) {
  const c = node.getComments({ maxBlankLines: 1 });
  ctx.report(node, node.name + " " + c.leading.map((x) => x.text).join("|") + " " + c.trailing.map((x) => x.kind + ":" + x.content).join("|"));
} } };`
	eq(t, scriptSyntax(t, "", code, [2]string{"w.js", window}), "2:5 Window a  line:a", "3:5 Window b  ", "6:5 Window c // c ")
}

const productsKt = `package com.example.db

/**
 * Products for sale.
 * @property name display name
 */
object Products : Table("products") {
    val name = varchar("name", 100)
    val price = integer("price")
}
`

// Synthetic case 2: a table object must document each column with @property.
func TestKDocPropertyTags(t *testing.T) {
	eq(t, customSyntax(t, `
rules:
  - id: ColumnNeedsDoc
    message: "missing @property $NAME"
    match:
      pattern: val $NAME = $_
      inside:
        kind: OBJECT_DECLARATION
        regex: ': Table\('
        not: { kdoc: { hasTag: property, tagSubjects: [$NAME] } }
`, "", productsKt), "9:5 ColumnNeedsDoc missing @property price")
	js := `export default { id: "ColumnNeedsDoc", visit: { OBJECT_DECLARATION(node, ctx) {
  const doc = node.comments.kdoc;
  if (!doc) { ctx.report(node, "no KDoc"); return; }
  const documented = doc.tags("property").map((s) => s.subject);
  ctx.report(doc, "summary: " + doc.summary + " / " + JSON.stringify(doc.sections));
  for (const p of node.text.matchAll(/val (\w+) =/g)) if (!documented.includes(p[1])) ctx.report(node, "missing @property " + p[1]);
} } };`
	eq(t, scriptSyntax(t, "", productsKt, [2]string{"doc.js", js}),
		`3:1 ColumnNeedsDoc summary: Products for sale. / [{"tag":"property","subject":"name","text":"display name"}]`,
		"3:1 ColumnNeedsDoc missing @property price")
	kdoc := "rules:\n  - id: K\n    message: m\n    match: { kind: CLASS, kdoc: %s }\n"
	code := "/**\n * Documented.\n * @see X\n */\nclass A\n// not a kdoc\nclass B\n/** Deprecated helper. @see Y */\nclass C\n"
	eq(t, customSyntax(t, strings.Replace(kdoc, "%s", "true", 1), "", code), "1:1 K m", "8:1 K m")
	eq(t, customSyntax(t, strings.Replace(kdoc, "%s", "false", 1), "", code), "6:1 K m")
	eq(t, customSyntax(t, strings.Replace(kdoc, "%s", "{ regex: Deprecated }", 1), "", code), "8:1 K m")
	eq(t, customSyntax(t, strings.Replace(kdoc, "%s", "{ hasTag: '@see' }", 1), "", code), "1:1 K m")
}

// Synthetic case 3: a marker comment only in test sources, and only with "Remove when:".
func TestCommentKindsAndFilePaths(t *testing.T) {
	rules := `
rules:
  - id: TempHackInMain
    message: TEMP-HACK markers are allowed in test sources only
    match: { kind: EOL_COMMENT, regex: 'TEMP-HACK\(', file: { path: '**/src/main/**' } }
  - id: TempHackFormat
    message: "TEMP-HACK needs TEMP-HACK(reason) and Remove when"
    match:
      any: [{ kind: EOL_COMMENT }, { kind: BLOCK_COMMENT }, { kind: KDOC }]
      regex: 'TEMP-HACK'
      not: { regex: 'TEMP-HACK\(\w+\): .* Remove when: ' }
`
	main := "package com.example\nfun foo() = 1 // TEMP-HACK(bug): returns 1\nval s = \"// TEMP-HACK(x): in a string\"\n"
	eq(t, customSyntaxAt(t, rules, "", "/project/src/main/kotlin/com/example/Foo.kt", main),
		"2:15 TempHackFormat TEMP-HACK needs TEMP-HACK(reason) and Remove when",
		"2:15 TempHackInMain TEMP-HACK markers are allowed in test sources only")
	test := "package com.example\n/* TEMP-HACK(bug): returns 1. Remove when: fixed */\nfun foo() = 1 // TEMP-HACK(bug): returns 1. Remove when: #12 is fixed\n"
	eq(t, customSyntaxAt(t, rules, "", "/project/src/test/kotlin/com/example/FooTest.kt", test))
	// Comments inside a @Suppress'd declaration follow normal suppression.
	eq(t, customSyntaxAt(t, rules, "", "/project/src/main/kotlin/com/example/Foo.kt",
		"@Suppress(\"TempHackInMain\", \"TempHackFormat\")\nfun foo(): Int {\n    // TEMP-HACK(bug)\n    return 1 // TEMP-HACK(bug)\n}\nfun bar() = 2 // TEMP-HACK(bug)\n"),
		"6:15 TempHackFormat TEMP-HACK needs TEMP-HACK(reason) and Remove when",
		"6:15 TempHackInMain TEMP-HACK markers are allowed in test sources only")
	// Scripts visit comment kinds too; string literals hold no comments.
	js := `export default { id: "Marker", visit: {
  EOL_COMMENT(node, ctx) { ctx.report(node, node.kind + " " + node.is("EOL_COMMENT")); },
  KDOC(node, ctx) { ctx.report(node, node.kind + " " + node.is("KDOC")); },
  KT_FILE(node, ctx) { for (const c of ctx.file.comments) ctx.report(c, c.kind + ":" + c.content + ":" + c.range + ":" + c.text.length); },
} };`
	eq(t, scriptSyntax(t, "", "/** Doc. */\nval s = \"// no\" // yes\n/* b */\n", [2]string{"m.js", js}),
		"1:1 Marker DOC_COMMENT true", "1:1 Marker kdoc:Doc.:0,11:11",
		"2:17 Marker EOL_COMMENT true", "2:17 Marker line:yes:28,34:6",
		"3:1 Marker block:b:35,42:7")
}

const fileInfoJS = `export default { id: "FileLayout", visit: {
  KT_FILE(node, ctx) {
    const f = ctx.file;
    ctx.report(node, JSON.stringify({ path: f.path, name: f.name, extension: f.extension, packageName: f.packageName, isScript: f.isScript, imports: f.imports }));
    const m = /^src\/\w+\/kotlin\/(.*)\/[^/]+$/.exec(f.path);
    if (m && m[1].replaceAll("/", ".") !== f.packageName) ctx.report(node, "package " + f.packageName + " does not match the directory " + m[1]);
  },
  CLASS(node, ctx) {
    const base = ctx.file.name.replace(/\.kts?$/, "");
    if (node.parent.kind === "KT_FILE" && /(Spec|Test)$/.test(node.name) && node.name !== base) ctx.report(node, node.name + " must be declared in " + node.name + ".kt");
  },
} };`

// File predicates: a test class in a file of another name, a package that does not match its
// directory.
func TestFilePredicates(t *testing.T) {
	code := "package com.example.a\n\nimport com.example.b.Helper\nimport com.example.c.*\nimport com.example.d.Thing as Alias\n\nclass FooSpec\n"
	eq(t, scriptSyntaxAt(t, "", "/project/src/test/kotlin/com/example/b/FooHelpers.kt", code, [2]string{"layout.js", fileInfoJS}),
		`1:1 FileLayout {"path":"src/test/kotlin/com/example/b/FooHelpers.kt","name":"FooHelpers.kt","extension":"kt","packageName":"com.example.a","isScript":false,"imports":[{"fqName":"com.example.b.Helper","alias":null,"star":false},{"fqName":"com.example.c","alias":null,"star":true},{"fqName":"com.example.d.Thing","alias":"Alias","star":false}]}`,
		"1:1 FileLayout package com.example.a does not match the directory com/example/b",
		"7:1 FileLayout FooSpec must be declared in FooSpec.kt")
	eq(t, scriptSyntaxAt(t, "", "/project/src/test/kotlin/com/example/a/FooSpec.kt", "package com.example.a\nclass FooSpec\n", [2]string{"layout.js", fileInfoJS}),
		`1:1 FileLayout {"path":"src/test/kotlin/com/example/a/FooSpec.kt","name":"FooSpec.kt","extension":"kt","packageName":"com.example.a","isScript":false,"imports":[]}`)
	eq(t, scriptSyntaxAt(t, "", "/project/build.gradle.kts", "val x = 1\n", [2]string{"layout.js", fileInfoJS}),
		`1:1 FileLayout {"path":"build.gradle.kts","name":"build.gradle.kts","extension":"kts","packageName":"","isScript":true,"imports":[]}`)

	rules := "rules:\n  - id: F\n    message: m\n    match: { kind: CLASS, file: %s }\n"
	run := func(file, path string) []string {
		return customSyntaxAt(t, strings.Replace(rules, "%s", file, 1), "", path, "package com.example.web\nclass A\n")
	}
	eq(t, run("{ path: '**/src/test/**' }", "/project/src/test/kotlin/A.kt"), "2:1 F m")
	eq(t, run("{ path: '**/src/test/**' }", "/project/src/main/kotlin/A.kt"))
	eq(t, run("{ notPath: ['**/src/test/**', '**/generated/**'] }", "/project/src/test/kotlin/A.kt"))
	eq(t, run("{ notPath: '**/src/test/**' }", "/project/src/main/kotlin/A.kt"), "2:1 F m")
	eq(t, run("{ name: '^A\\.kt$' }", "/project/src/main/kotlin/A.kt"), "2:1 F m")
	eq(t, run("{ name: 'Test\\.kt$' }", "/project/src/main/kotlin/A.kt"))
	eq(t, run("{ package: '^com\\.example\\.web$', path: 'src/**' }", "/project/src/main/kotlin/A.kt"), "2:1 F m")
	eq(t, run("{ package: '\\.db$' }", "/project/src/main/kotlin/A.kt"))
}

// extends: another instance of a rule with its own id, path filters and options.
func TestExtendsRuleInstances(t *testing.T) {
	rulesYAML := `
rules:
  - id: ForbiddenImportMain
    message: "forbidden import $X"
    excludes: ['**/test/**']
    match: { kind: IMPORT_DIRECTIVE, pattern: "import $X" , regex: 'org\.junit' }
  - id: ForbiddenImportTest
    extends: ForbiddenImportMain
    includes: ['**/test/**']
    message: "tests must not import $X"
  - id: ForbiddenImportInactive
    extends: ForbiddenImportTest
    active: false
`
	code := "import org.junit.Test\nimport com.example.A\n"
	eq(t, customSyntaxAt(t, rulesYAML, "", "/project/src/main/kotlin/A.kt", code), "1:1 ForbiddenImportMain forbidden import org.junit.Test")
	eq(t, customSyntaxAt(t, rulesYAML, "", "/project/src/test/kotlin/A.kt", code), "1:1 ForbiddenImportTest tests must not import org.junit.Test")
	eq(t, customSyntaxAt(t, rulesYAML, "custom:\n  ForbiddenImportInactive:\n    active: true\n", "/project/src/test/kotlin/A.kt", code),
		"1:1 ForbiddenImportInactive tests must not import org.junit.Test", "1:1 ForbiddenImportTest tests must not import org.junit.Test")
	// detekt.yml configures each instance on its own; @Suppress names one instance.
	eq(t, customSyntaxAt(t, rulesYAML, "custom:\n  ForbiddenImportMain:\n    active: false\n", "/project/src/test/kotlin/A.kt", code), "1:1 ForbiddenImportTest tests must not import org.junit.Test")
	eq(t, customSyntaxAt(t, rulesYAML, "", "/project/src/test/kotlin/A.kt", "@file:Suppress(\"ForbiddenImportTest\")\n"+code))

	// A script rule: each instance has its own options.
	dir, _ := writeScripts(t, [2]string{"forbidden.js", `export default { id: "ForbiddenCall", severity: "warning", visit: { CALL_EXPRESSION(node, ctx) {
  if ((ctx.options.names || []).includes(node.callee?.text)) ctx.report(node, "forbidden " + node.callee.text + " (" + (ctx.options.reason || "-") + ")");
} } };`})
	f := filepath.Join(dir, CustomRulesFileName)
	if err := os.WriteFile(f, []byte(`
scripts: ['forbidden.js']
rules:
  - id: ForbiddenCallInTests
    extends: ForbiddenCallMain
    includes: ['**/test/**']
    options: { names: [sleep], reason: flaky }
  - id: ForbiddenCallMain
    extends: ForbiddenCall
    excludes: ['**/test/**']
    options: { names: [println] }
`), 0o644); err != nil {
		t.Fatal(err)
	}
	rules, err := LoadCustomRules(f)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, r := range rules {
		ids = append(ids, r.Meta.ID)
	}
	eq(t, ids, "ForbiddenCall", "ForbiddenCallMain", "ForbiddenCallInTests")
	code = "fun f() {\n    println(1)\n    sleep(1)\n}\n"
	config := "custom:\n  ForbiddenCall:\n    names: [sleep, println]\n  ForbiddenCallMain:\n    reason: config\n"
	eq(t, renderIssues(lintWithCustom(t, rules, config, "/project/src/main/kotlin/A.kt", code)),
		"2:5 ForbiddenCall forbidden println (-)", "2:5 ForbiddenCallMain forbidden println (config)", "3:5 ForbiddenCall forbidden sleep (-)")
	issues := lintWithCustom(t, rules, config, "/project/src/test/kotlin/A.kt", code)
	eq(t, renderIssues(issues),
		"2:5 ForbiddenCall forbidden println (-)", "3:5 ForbiddenCall forbidden sleep (-)", "3:5 ForbiddenCallInTests forbidden sleep (flaky)")
	for _, i := range issues {
		if i.Severity != SeverityWarning {
			t.Errorf("%s: severity %v, want the script's warning", i.Rule, i.Severity)
		}
	}
}

func TestInvalidWS3Rules(t *testing.T) {
	for yaml, want := range map[string]string{
		"rules:\n  - id: A\n    extends: Missing\n":                                                                            "unknown rule `Missing`",
		"rules:\n  - id: A\n    extends: B\n  - id: B\n    extends: A\n":                                                       "`extends` cycle",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN }\n  - id: A\n    extends: A\n":                             "duplicate rule id `A`",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN }\n  - id: B\n    extends: A\n    match: { kind: CLASS }\n": "unknown key `match`",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN }\n  - id: B\n    extends: A\n    options: { x: 1 }\n":      "`options` apply to script rules",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN, comment: { position: above } }\n":                          "`position` must be leading, trailing or any",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN, kdoc: 1 }\n":                                               "`kdoc` must be true, false or a mapping",
		"rules:\n  - id: A\n    message: m\n    match: { kind: FUN, file: { dir: x } }\n":                                      "unknown file predicate `dir`",
		"rules:\n  - id: A\n    message: m\n    match: { file: { name: x } }\n":                                                "cannot tell which nodes to visit",
	} {
		if _, err := ParseCustomRules(yaml); err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%q: %v, want %q", yaml, err, want)
		}
	}
}

// A path that only shares a textual prefix with the base is outside it.
func TestFilePathOutsideBase(t *testing.T) {
	js := `export default { id: "P", visit: { KT_FILE(node, ctx) { ctx.report(node, ctx.file.path); } } };`
	eq(t, scriptSyntaxAt(t, "", "/project-other/src/A.kt", "val x = 1\n", [2]string{"p.js", js}), "1:1 P /project-other/src/A.kt")
	eq(t, scriptSyntaxAt(t, "", "/project/src/A.kt", "val x = 1\n", [2]string{"p.js", js}), "1:1 P src/A.kt")
	rules := "rules:\n  - id: F\n    message: m\n    match: { kind: PROPERTY, file: { path: 'other/**' } }\n"
	eq(t, customSyntaxAt(t, rules, "", "/project-other/src/A.kt", "val x = 1\n"))
}

// A comment that spans lines ends the trailing comments; later lines' comments are not trailing.
func TestTrailingStopsAtMultiLineComment(t *testing.T) {
	js := `export default { id: "T", visit: { PROPERTY(node, ctx) { ctx.report(node, node.comments.trailing.map((c) => c.content).join("|")); } } };`
	eq(t, scriptSyntax(t, "", "val a = 1 /* one\n two */ // next line\nval b = 2 /* x */ // y\n", [2]string{"t.js", js}),
		"1:1 T one\n two", "3:1 T x|y")
}

// Chained extends instances never see the options of the entry they extend, and every
// instance runs in an engine of its own (no shared module or ctx.file state).
func TestExtendsInstancesAreIndependent(t *testing.T) {
	dir, _ := writeScripts(t, [2]string{"count.js", `let seen = 0;
export default { id: "Count", visit: { CALL_EXPRESSION(node, ctx) {
  seen++;
  ctx.file.imports.push({ fqName: "mutated" });
  ctx.report(node, seen + " " + JSON.stringify(ctx.options.names ?? null) + " " + ctx.file.imports.length);
} } };`})
	f := filepath.Join(dir, CustomRulesFileName)
	if err := os.WriteFile(f, []byte(`
scripts: ['count.js']
rules:
  - id: CountB
    extends: Count
    options: { names: [b] }
  - id: CountC
    extends: CountB
`), 0o644); err != nil {
		t.Fatal(err)
	}
	rules, err := LoadCustomRules(f)
	if err != nil {
		t.Fatal(err)
	}
	eq(t, renderIssues(lintWithCustom(t, rules, "", "/project/src/A.kt", "fun f() = g()\n")),
		"1:11 Count 1 null 1", "1:11 CountB 1 [\"b\"] 1", "1:11 CountC 1 null 1")
}
