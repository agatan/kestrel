package lint

import (
	"fmt"
	"maps"
	"math/rand/v2"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strings"
	"testing"
)

// The two-phase rules of the WS-6 scenarios (docs/CUSTOM_RULES.md shows them too).

const duplicateTableNameJS = `
const TABLE = new RegExp('^Table\\(\\s*"([^"]*)"\\s*\\)$');

export default {
  id: "DuplicateTableName",
  collect: {
    SUPER_TYPE_CALL_ENTRY(node, ctx) {
      const m = TABLE.exec(node.text);
      if (!m) return;
      let decl = node.parent;
      while (decl && decl.kind !== "OBJECT_DECLARATION" && decl.kind !== "CLASS") decl = decl.parent;
      if (decl) ctx.emit(m[1], { name: decl.name }, decl);
    },
  },
  finish(index, ctx) {
    for (const key of index.keys()) {
      const [first, ...rest] = index.get(key);
      for (const e of rest) {
        if (e.module !== first.module) {
          ctx.reportAt(e, '"' + key + '" is already defined by ' + first.data.name + " in " + first.module);
        }
      }
    }
  },
};
`

const unregisteredTableJS = `
const TABLE = new RegExp('^Table\\(\\s*"([^"]*)"\\s*\\)$');

export default {
  id: "UnregisteredTable",
  collect: {
    SUPER_TYPE_CALL_ENTRY(node, ctx) {
      if (!TABLE.test(node.text)) return;
      let decl = node.parent;
      while (decl && decl.kind !== "OBJECT_DECLARATION") decl = decl.parent;
      if (decl) ctx.emit("declared", decl.name, decl);
    },
    VALUE_ARGUMENT(node, ctx) {
      // tables = listOf(A, B)
      if (!/^tables\s*=/.test(node.text)) return;
      const call = node.children.find((c) => c.kind === "CALL_EXPRESSION");
      if (!call || call.callee?.text !== "listOf") return;
      for (const a of call.arguments) ctx.emit("registered", a.text, a);
    },
  },
  finish(index, ctx) {
    const registered = new Set(index.get("registered").map((e) => e.data));
    for (const e of index.get("declared")) {
      if (!registered.has(e.data)) ctx.reportAt(e, e.data + " is not referenced from any tables = listOf(...)");
    }
  },
};
`

const singleUseInputJS = `
export default {
  id: "SingleUseInput",
  collect: {
    CLASS(node, ctx) {
      if (node.name && node.name.endsWith("Input")) ctx.emit(node.name, "declaration");
    },
    USER_TYPE(node, ctx) {
      if (node.text.endsWith("Input")) ctx.emit(node.text, "use");
    },
  },
  finish(index, ctx) {
    for (const name of index.keys()) {
      const entries = index.get(name);
      const decl = entries.find((e) => e.data === "declaration");
      if (!decl) continue;
      const files = new Set(entries.filter((e) => e.data === "use").map((e) => e.file));
      if (files.size === 1 && !files.has(decl.file)) {
        const [file] = files;
        ctx.reportAt(decl, name + " is only used in " + file.split("/").pop() + ": declare it there");
      }
    }
  },
};
`

func projectEngine(t *testing.T, config string, scripts ...[2]string) *Engine {
	t.Helper()
	_, paths := writeScripts(t, scripts...)
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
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
	return e
}

// sources are files under /project by relative path.
func sources(files map[string]string) []Source {
	var out []Source
	for _, p := range slices.Sorted(func(yield func(string) bool) {
		for p := range files {
			if !yield(p) {
				return
			}
		}
	}) {
		out = append(out, Source{Path: "/project/" + p, Text: []byte(files[p])})
	}
	return out
}

func renderProjectIssues(issues []Issue) []string {
	out := []string{}
	for _, i := range issues {
		out = append(out, fmt.Sprintf("%s:%d:%d %s %s", strings.TrimPrefix(i.Path, "/project/"), i.Line, i.Column, i.Rule, i.Message))
	}
	return out
}

func lintProjectFiles(t *testing.T, e *Engine, files []Source) []string {
	t.Helper()
	issues, err := e.LintFiles(files)
	if err != nil {
		t.Fatal(err)
	}
	return renderProjectIssues(issues)
}

const (
	usersKt     = "package com.example.a\n\nobject Users : Table(\"users\")\n"
	fakeUsersKt = "package com.example.b\n\nobject FakeUsers : Table(\"users\")\n"
)

func tableFiles() map[string]string {
	return map[string]string{
		"module-a/src/main/kotlin/com/example/a/Users.kt":     usersKt,
		"module-b/src/test/kotlin/com/example/b/FakeUsers.kt": fakeUsersKt,
		// Same module as Users: not a cross-module duplicate.
		"module-a/src/main/kotlin/com/example/a/Accounts.kt": "package com.example.a\n\nobject Accounts : Table(\"accounts\")\nobject LegacyAccounts : Table(\"accounts\")\n",
	}
}

func TestTwoPhaseDuplicateTableName(t *testing.T) {
	js := [2]string{"duplicateTableName.js", duplicateTableNameJS}
	e := projectEngine(t, "", js)
	eq(t, lintProjectFiles(t, e, sources(tableFiles())),
		`module-b/src/test/kotlin/com/example/b/FakeUsers.kt:3:1 DuplicateTableName "users" is already defined by Users in module-a`)

	// Modules known (kestrel check: the Gradle projects) take precedence over directories.
	e.Modules = map[string]string{
		"/project/module-a/src/main/kotlin/com/example/a/Users.kt":     ":app",
		"/project/module-b/src/test/kotlin/com/example/b/FakeUsers.kt": ":app",
	}
	eq(t, lintProjectFiles(t, e, sources(tableFiles())))
	e.Modules["/project/module-b/src/test/kotlin/com/example/b/FakeUsers.kt"] = ":fixtures"
	eq(t, lintProjectFiles(t, e, sources(tableFiles())),
		`module-b/src/test/kotlin/com/example/b/FakeUsers.kt:3:1 DuplicateTableName "users" is already defined by Users in :app`)
}

// @Suppress on the anchored declaration (or the whole file) drops the finding anchored there;
// the suppressed file is still collected, so it still counts for the findings of other files.
func TestTwoPhaseSuppression(t *testing.T) {
	js := [2]string{"duplicateTableName.js", duplicateTableNameJS}
	e := projectEngine(t, "", js)
	files := tableFiles()
	files["module-b/src/test/kotlin/com/example/b/FakeUsers.kt"] = "package com.example.b\n\n@Suppress(\"DuplicateTableName\")\nobject FakeUsers : Table(\"users\")\n"
	eq(t, lintProjectFiles(t, e, sources(files)))

	files = tableFiles()
	files["module-a/src/main/kotlin/com/example/a/Users.kt"] = "@file:Suppress(\"DuplicateTableName\")\n" + usersKt
	files["module-c/src/main/kotlin/com/example/c/MoreUsers.kt"] = "package com.example.c\n\nobject MoreUsers : Table(\"users\")\n"
	eq(t, lintProjectFiles(t, e, sources(files)),
		`module-b/src/test/kotlin/com/example/b/FakeUsers.kt:3:1 DuplicateTableName "users" is already defined by Users in module-a`,
		`module-c/src/main/kotlin/com/example/c/MoreUsers.kt:3:1 DuplicateTableName "users" is already defined by Users in module-a`)

	// ignoreAnnotated applies at the anchor as well.
	e = projectEngine(t, "custom:\n  DuplicateTableName:\n    ignoreAnnotated: ['Fixture']\n", js)
	files = tableFiles()
	files["module-b/src/test/kotlin/com/example/b/FakeUsers.kt"] = "package com.example.b\n\n@Fixture\nobject FakeUsers : Table(\"users\")\n"
	eq(t, lintProjectFiles(t, e, sources(files)))
}

// includes/excludes limit the files collect sees.
func TestTwoPhasePathFilters(t *testing.T) {
	js := [2]string{"duplicateTableName.js", duplicateTableNameJS}
	eq(t, lintProjectFiles(t, projectEngine(t, "custom:\n  DuplicateTableName:\n    excludes: ['**/test/**']\n", js), sources(tableFiles())))
	eq(t, lintProjectFiles(t, projectEngine(t, "custom:\n  DuplicateTableName:\n    includes: ['**/main/**']\n", js), sources(tableFiles())))
	eq(t, lintProjectFiles(t, projectEngine(t, "custom:\n  DuplicateTableName:\n    active: false\n", js), sources(tableFiles())))
}

func TestTwoPhaseUnregisteredTable(t *testing.T) {
	e := projectEngine(t, "", [2]string{"unregisteredTable.js", unregisteredTableJS})
	eq(t, lintProjectFiles(t, e, sources(map[string]string{
		"app/src/main/kotlin/com/example/Tables.kt": "package com.example\n\nobject Orders : Table(\"orders\")\nobject Archive : Table(\"archive\")\n",
		"app/src/main/kotlin/com/example/Schema.kt": "package com.example\n\nval schema = Schema(tables = listOf(Orders))\n",
	})), "app/src/main/kotlin/com/example/Tables.kt:4:1 UnregisteredTable Archive is not referenced from any tables = listOf(...)")
}

func TestTwoPhaseSingleUseInput(t *testing.T) {
	e := projectEngine(t, "", [2]string{"singleUseInput.js", singleUseInputJS})
	eq(t, lintProjectFiles(t, e, sources(map[string]string{
		"app/src/main/kotlin/com/example/Inputs.kt":      "package com.example\n\ndata class RenameFooInput(val name: String)\ndata class SharedInput(val id: Int)\n",
		"app/src/main/kotlin/com/example/FooMutation.kt": "package com.example\n\nfun rename(input: RenameFooInput, s: SharedInput) = input.name\n",
		"app/src/main/kotlin/com/example/BarMutation.kt": "package com.example\n\nfun bar(s: SharedInput) = s.id\n",
	})), "app/src/main/kotlin/com/example/Inputs.kt:3:1 SingleUseInput RenameFooInput is only used in FooMutation.kt: declare it there")
}

// The findings do not depend on the number of workers or the order of the files.
func TestTwoPhaseIsDeterministic(t *testing.T) {
	files := map[string]string{}
	for i := range 40 {
		files[fmt.Sprintf("module-%d/src/main/kotlin/com/example/T%d.kt", i%7, i)] = fmt.Sprintf("package com.example\n\nobject T%d : Table(\"t%d\")\nobject U%d : Table(\"shared\")\n", i, i%5, i)
	}
	js := [2]string{"duplicateTableName.js", duplicateTableNameJS}
	run := func(procs int, shuffle bool) []string {
		defer runtime.GOMAXPROCS(runtime.GOMAXPROCS(procs))
		src := sources(files)
		if shuffle {
			r := rand.New(rand.NewPCG(1, 2))
			r.Shuffle(len(src), func(i, j int) { src[i], src[j] = src[j], src[i] })
		}
		return lintProjectFiles(t, projectEngine(t, "", js), src)
	}
	j1 := run(1, false)
	if len(j1) < 30 {
		t.Fatalf("too few findings to compare: %q", j1)
	}
	for _, c := range []struct {
		procs   int
		shuffle bool
	}{{8, false}, {8, true}, {1, true}} {
		if got := run(c.procs, c.shuffle); !reflect.DeepEqual(got, j1) {
			t.Errorf("-j%d shuffled=%v differs from -j1:\n%q\n%q", c.procs, c.shuffle, got, j1)
		}
	}
	// Finish sorts the facts it is given (kestrel check passes cached and fresh ones).
	e := projectEngine(t, "", js)
	var facts []Fact
	w := e.NewWorker()
	for _, s := range sources(files) {
		_, f, err := w.LintText(s.Path, s.Text)
		if err != nil {
			t.Fatal(err)
		}
		facts = append(facts, f...)
	}
	slices.Reverse(facts)
	issues, err := e.Finish(facts)
	if err != nil {
		t.Fatal(err)
	}
	SortIssues(issues)
	if got := renderProjectIssues(issues); !reflect.DeepEqual(got, j1) {
		t.Errorf("Finish over reversed facts differs:\n%q\n%q", got, j1)
	}
}

// The entries of the index: key, data, file, range, line, col, module; emit anchors at the
// visited node by default, and reportAt accepts an entry's file and range.
func TestTwoPhaseIndexEntries(t *testing.T) {
	js := `
export default {
  id: "Dump",
  collect: { OBJECT_DECLARATION(node, ctx) { ctx.emit(node.name, { n: node.name.length, nested: [1, "x"] }); } },
  finish(index, ctx) {
    for (const e of index.entries()) {
      ctx.reportAt({ file: e.file, range: e.range.slice() }, JSON.stringify([e.key, e.data, e.file, e.range, e.line, e.col, e.module, index.keys(), index.get(e.key).length, index.get("missing").length, ctx.options.flag ?? null, ctx.semantic]));
    }
  },
};
`
	e := projectEngine(t, "custom:\n  Dump:\n    flag: on\n", [2]string{"dump.js", js})
	eq(t, lintProjectFiles(t, e, sources(map[string]string{
		"m/A.kt": "package com.example\n\nobject B\nobject A\n",
		"Top.kt": "object A\n",
	})),
		`Top.kt:1:1 Dump ["A",{"n":1,"nested":[1,"x"]},"Top.kt",[0,8],1,1,"",["A","B"],2,0,"on",null]`,
		`m/A.kt:3:1 Dump ["B",{"n":1,"nested":[1,"x"]},"m/A.kt",[21,29],3,1,"m",["A","B"],1,0,"on",null]`,
		`m/A.kt:4:1 Dump ["A",{"n":1,"nested":[1,"x"]},"m/A.kt",[30,38],4,1,"m",["A","B"],2,0,"on",null]`)
}

func TestTwoPhaseErrors(t *testing.T) {
	for name, c := range map[string]struct{ js, want string }{
		"no finish":   {`export default { id: "X", collect: { FUN() {} } };`, "needs a `finish` function"},
		"both shapes": {`export default { id: "X", visit: { FUN() {} }, collect: { FUN() {} }, finish() {} };`, "both `visit` and `collect`"},
		"no collect":  {`export default { id: "X", visit: { FUN() {} }, finish() {} };`, "`finish` needs a `collect` object"},
		"bad kind":    {`export default { id: "X", collect: { NOPE() {} }, finish() {} };`, "unknown node kind `NOPE` in `collect`"},
	} {
		_, paths := writeScripts(t, [2]string{"x.js", c.js})
		if _, err := loadScriptRules(paths, "custom"); err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: %v", name, err)
		}
	}
	for name, c := range map[string]struct{ js, want string }{
		"finish throws":       {`export default { id: "X", collect: { FUN(n, ctx) { ctx.emit("k", 1); } }, finish() { throw new Error("boom"); } };`, "script rule X: finish: boom"},
		"forged anchor":       {`export default { id: "X", collect: { FUN(n, ctx) { ctx.emit("k", 1); } }, finish(index, ctx) { ctx.reportAt({ file: "nope", range: [0, 1] }, "m"); } };`, "not an entry of the index"},
		"unserializable data": {`export default { id: "X", collect: { FUN(n, ctx) { ctx.emit("k", 1n); } }, finish() {} };`, "script rule X"},
		"report in collect":   {`export default { id: "X", collect: { FUN(n, ctx) { ctx.report(n, "m"); } }, finish() {} };`, "script rule X"},
	} {
		_, paths := writeScripts(t, [2]string{"x.js", c.js})
		rules, err := loadScriptRules(paths, "custom")
		if err != nil {
			t.Fatal(err)
		}
		if err := lintWithCustomErr(t, rules, "fun f() = 1"); err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: %v", name, err)
		}
	}
	t.Setenv("KESTREL_SCRIPT_TIMEOUT", "300ms")
	_, paths := writeScripts(t, [2]string{"x.js", `export default { id: "X", collect: { FUN(n, ctx) { ctx.emit("k", 1); } }, finish() { for (;;) {} } };`})
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	if err := lintWithCustomErr(t, rules, "fun f() = 1"); err == nil || !strings.Contains(err.Error(), "timed out") {
		t.Errorf("endless finish: %v", err)
	}
}

// ctx.emit takes JSON data only: anything JSON.stringify would drop or change is a TypeError.
func TestTwoPhaseEmitRejectsNonJSON(t *testing.T) {
	for data, want := range map[string]string{
		"() => 1":          "data is a function",
		"Symbol('s')":      "data is a symbol",
		"{ a: undefined }": "data.a is undefined",
		"[1, () => 1]":     "data[1] is a function",
		"{ n: NaN }":       "data.n is NaN",
		"[Infinity]":       "data[0] is Infinity",
		"new Map()":        "data is not a plain object or array",
		"1n":               "data is a bigint",
		"(() => { const o = {}; o.self = o; return o; })()": "data.self is circular",
		"{ [Symbol('k')]: 1 }":                              "data has symbol keys",
	} {
		js := "export default { id: \"X\", collect: { FUN(n, ctx) { ctx.emit(\"k\", " + data + "); } }, finish() {} };"
		_, paths := writeScripts(t, [2]string{"x.js", js})
		rules, err := loadScriptRules(paths, "custom")
		if err != nil {
			t.Fatal(err)
		}
		if err := lintWithCustomErr(t, rules, "fun f() = 1"); err == nil || !strings.Contains(err.Error(), "ctx.emit: "+want) {
			t.Errorf("%s: %v", data, err)
		}
	}
	// Omitted data is null; shared (non-circular) references and null prototypes are JSON.
	js := `export default { id: "X", collect: { FUN(n, ctx) {
    const shared = { s: 1 };
    const bare = Object.create(null); bare.b = [true, null, "x", 1.5];
    ctx.emit("u"); ctx.emit("d", { a: shared, b: shared, c: bare });
  } },
  finish(index, ctx) { for (const e of index.entries()) ctx.reportAt(e, e.key + "=" + JSON.stringify(e.data)); } };`
	e := projectEngine(t, "", [2]string{"x.js", js})
	eq(t, lintProjectFiles(t, e, sources(map[string]string{"A.kt": "fun f() = 1\n"})),
		`A.kt:1:1 X u=null`, `A.kt:1:1 X d={"a":{"s":1},"b":{"s":1},"c":{"b":[true,null,"x",1.5]}}`)
}

// A getter or Proxy trap of the rule's export that throws is an error, at load time and when the
// per-file engine reads the handlers, not a panic.
func TestScriptExportGettersThatThrow(t *testing.T) {
	for name, js := range map[string]string{
		"id":      `export default { get id() { throw new Error("boom-id"); }, visit: { FUN() {} } };`,
		"visit":   `export default { id: "X", get visit() { throw new Error("boom-visit"); } };`,
		"collect": `export default { id: "X", get collect() { throw new Error("boom-collect"); }, finish() {} };`,
		"finish":  `export default { id: "X", collect: { FUN() {} }, get finish() { throw new Error("boom-finish"); } };`,
		"handler": `export default { id: "X", visit: { get FUN() { throw new Error("boom-handler"); } } };`,
		"proxy":   `export default new Proxy({}, { get() { throw new Error("boom-proxy"); } });`,
	} {
		_, paths := writeScripts(t, [2]string{"x.js", js})
		if _, err := loadScriptRules(paths, "custom"); err == nil || !strings.Contains(err.Error(), "boom-"+name) || !strings.Contains(err.Error(), "x.js") {
			t.Errorf("%s: %v", name, err)
		}
	}
	// Loads, then throws in the per-file engine (which has the native bridge __k).
	for name, js := range map[string]string{
		"visit":   `export default { id: "X", get visit() { if (globalThis.__k) throw new Error("boom-run"); return { FUN() {} }; } };`,
		"collect": `export default { id: "X", get collect() { if (globalThis.__k) throw new Error("boom-run"); return { FUN() {} }; }, finish() {} };`,
	} {
		_, paths := writeScripts(t, [2]string{"x.js", js})
		rules, err := loadScriptRules(paths, "custom")
		if err != nil {
			t.Fatal(err)
		}
		if err := lintWithCustomErr(t, rules, "fun f() = 1"); err == nil || !strings.Contains(err.Error(), "boom-run") {
			t.Errorf("%s: %v", name, err)
		}
	}
}

// An entry index that is not in the index (a script tampering with the index's lookup) is a
// TypeError of the script, not a Go panic.
func TestTwoPhaseReportAtOutOfRange(t *testing.T) {
	for _, i := range []string{"99", "1e12", "2 ** 31"} {
		js := `export default { id: "X", collect: { FUN(n, ctx) { ctx.emit("k", 1); } },
  finish(index, ctx) { const e = index.entries()[0]; Map.prototype.get = () => ` + i + `; ctx.reportAt(e, "m"); } };`
		_, paths := writeScripts(t, [2]string{"x.js", js})
		rules, err := loadScriptRules(paths, "custom")
		if err != nil {
			t.Fatal(err)
		}
		if err := lintWithCustomErr(t, rules, "fun f() = 1"); err == nil || !strings.Contains(err.Error(), "ctx.reportAt:") {
			t.Errorf("%s: %v", i, err)
		}
	}
}

// finish runs once per run even when no file emitted a fact (or no file was linted).
func TestTwoPhaseFinishRunsOnEmptyIndex(t *testing.T) {
	js := `export default { id: "X", collect: { CLASS(n, ctx) { ctx.emit("k", 1); } },
  finish(index) { throw new Error("finish ran with " + index.entries().length + " entries and " + index.keys().length + " keys"); } };`
	e := projectEngine(t, "", [2]string{"x.js", js})
	for _, files := range [][]Source{nil, sources(map[string]string{"A.kt": "fun f() = 1\n"})} {
		if _, err := e.LintFiles(files); err == nil || !strings.Contains(err.Error(), "finish ran with 0 entries and 0 keys") {
			t.Errorf("%d files: %v", len(files), err)
		}
	}
	if _, err := e.Finish(nil); err == nil || !strings.Contains(err.Error(), "finish ran with 0") {
		t.Errorf("Finish(nil): %v", err)
	}
}

// Under kestrel lint (no Gradle model) an entry's module is the nearest directory with a build
// file, else the directory holding `src`, else the top-level directory: nested modules of one
// top-level directory stay apart.
func TestTwoPhaseModuleOfNestedModules(t *testing.T) {
	dir := writeTree(t, moduleTreeFiles)
	var paths []string
	for _, p := range slices.Sorted(maps.Keys(moduleTreeFiles)) {
		if strings.HasSuffix(p, ".kt") {
			paths = append(paths, dir+"/"+p)
		}
	}
	eq(t, moduleEntries(t, dir, paths...),
		`["Top.kt",""]`,
		`["libs/other/src/main/kotlin/com/example/O.kt","libs/other"]`,
		`["libs/shared/src/main/kotlin/com/example/src/O.kt","libs/shared"]`,
		`["scripts/tools/O.kt","scripts"]`,
		`["services/billing/src/test/kotlin/com/example/O.kt","services/billing"]`,
		`["services/orders/api/src/main/kotlin/com/example/O.kt","services/orders/api"]`,
		`["services/orders/src/main/kotlin/com/example/O.kt","services/orders"]`,
		`["src/main/kotlin/com/example/O.kt","src"]`)
}

// Relative targets (as given on the command line) and a relative or `/` base resolve to the
// same modules; a path outside the base (also through `..`) has none, and no directory above
// the base is probed for build files.
func TestTwoPhaseModuleOfPathForms(t *testing.T) {
	dir := writeTree(t, moduleTreeFiles)
	t.Chdir(dir)
	eq(t, moduleEntries(t, dir, "services/orders/src/main/kotlin/com/example/O.kt", "./libs/other/src/main/kotlin/com/example/O.kt"),
		`["libs/other/src/main/kotlin/com/example/O.kt","libs/other"]`,
		`["services/orders/src/main/kotlin/com/example/O.kt","services/orders"]`)
	eq(t, moduleEntries(t, ".", "services/billing/src/test/kotlin/com/example/O.kt"),
		`["services/billing/src/test/kotlin/com/example/O.kt","services/billing"]`)
	// Base services/orders/api: services/orders (above it) has a build file but is not looked
	// at (nor is the base's own), so src/ falls back to its top-level directory; ../../billing
	// is outside.
	outside := "services/orders/api/../../billing/src/test/kotlin/com/example/O.kt"
	eq(t, moduleEntries(t, filepath.Join(dir, "services/orders/api"), dir+"/services/orders/api/src/main/kotlin/com/example/O.kt", outside),
		`["`+outside+`",""]`,
		`["src/main/kotlin/com/example/O.kt","src"]`)
	// The file system root as the base.
	real, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	rel := strings.TrimPrefix(real, "/")
	eq(t, moduleEntries(t, "/", real+"/libs/other/src/main/kotlin/com/example/O.kt"),
		`["`+rel+`/libs/other/src/main/kotlin/com/example/O.kt","`+rel+`/libs/other"]`)
}

var moduleTreeFiles = map[string]string{
	// Build files: the nearest wins (a nested module inside another module's directory).
	"services/orders/build.gradle.kts":                     "",
	"services/orders/src/main/kotlin/com/example/O.kt":     moduleObj,
	"services/orders/api/build.gradle":                     "",
	"services/orders/api/src/main/kotlin/com/example/O.kt": moduleObj,
	"services/billing/pom.xml":                             "",
	"services/billing/src/test/kotlin/com/example/O.kt":    moduleObj,
	// No build file: the directory holding src.
	"libs/shared/src/main/kotlin/com/example/src/O.kt": moduleObj,
	"libs/other/src/main/kotlin/com/example/O.kt":      moduleObj,
	// Neither: the top-level directory; src at the top keeps it.
	"scripts/tools/O.kt":               moduleObj,
	"src/main/kotlin/com/example/O.kt": moduleObj,
	"Top.kt":                           moduleObj,
}

const moduleObj = "package com.example\n\nobject O\n"

// moduleEntries lints paths with base and returns the [file, module] of each index entry.
func moduleEntries(t *testing.T, base string, paths ...string) []string {
	t.Helper()
	js := `
export default {
  id: "Modules",
  collect: { OBJECT_DECLARATION(node, ctx) { ctx.emit(node.name, {}); } },
  finish(index, ctx) {
    for (const e of index.entries()) ctx.reportAt(e, JSON.stringify([e.file, e.module]));
  },
};
`
	_, scripts := writeScripts(t, [2]string{"modules.js", js})
	rules, err := loadScriptRules(scripts, "custom")
	if err != nil {
		t.Fatal(err)
	}
	cfg, err := ParseConfig("")
	if err != nil {
		t.Fatal(err)
	}
	e, err := NewEngine(nil, cfg, base)
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(rules, cfg); err != nil {
		t.Fatal(err)
	}
	var srcs []Source
	for _, p := range paths {
		srcs = append(srcs, Source{Path: p, Text: []byte(moduleObj)})
	}
	issues, err := e.LintFiles(srcs)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, i := range issues {
		got = append(got, i.Message)
	}
	slices.Sort(got)
	return got
}
