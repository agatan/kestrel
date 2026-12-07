package lint

import (
	"errors"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/syntax"
)

const basePath = "/project/src/Test.kt"

// fakeBase is a base revision of in-memory files (by linted path).
type fakeBase struct {
	files map[string]string
	err   error
	reads int
}

func (f *fakeBase) File(path string) (string, []byte, bool, error) {
	f.reads++
	if f.err != nil {
		return "", nil, false, f.err
	}
	text, ok := f.files[path]
	if !ok {
		return "", nil, false, nil
	}
	return strings.TrimPrefix(path, "/project/"), []byte(text), true, nil
}

// lintWithBase lints code at basePath with rev as the base revision (nil: no --base-ref).
func lintWithBase(t *testing.T, rules []CustomRule, rev BaseRevision, code string) ([]string, error) {
	t.Helper()
	cfg, _ := ParseConfig("")
	e, err := NewEngine(nil, cfg, "/project")
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(rules, cfg); err != nil {
		t.Fatal(err)
	}
	e.BaseRevision = rev
	tree, err := syntax.ParseFile([]byte(code))
	if err != nil {
		t.Fatal(err)
	}
	issues, err := e.Lint(basePath, tree)
	return renderIssues(issues), err
}

func mustLintWithBase(t *testing.T, rules []CustomRule, rev BaseRevision, code string) []string {
	t.Helper()
	out, err := lintWithBase(t, rules, rev, code)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func baseOf(code string) *fakeBase { return &fakeBase{files: map[string]string{basePath: code}} }

func TestDeclarationKeys(t *testing.T) {
	code := `package com.example.api

class FooQuery(val id: Int) {
    constructor(name: String) : this(0)
    fun search(q: String, limit: Int? = null): List<String> {
        fun local(x: Int) = x
        val l = { y: Int -> y }
        return emptyList()
    }
    val size: Int get() = 0
    companion object { fun create() = FooQuery(0) }
    object Named
    enum class E { A }
}

fun String.ext(a: Int) = a
val Int.prop: Int get() = this
typealias Alias = FooQuery
val anon = object { fun hidden() = 1 }
`
	tree, err := syntax.ParseFile([]byte(code))
	if err != nil {
		t.Fatal(err)
	}
	var keys []string
	for i := 0; i < tree.Len(); i++ {
		n := syntax.NodeID(i)
		if k, ok := declarationKey(tree, n, false); ok {
			keys = append(keys, k)
		}
	}
	eq(t, keys,
		"com.example.api.FooQuery",
		"com.example.api.FooQuery.constructor(id)",
		"com.example.api.FooQuery.constructor(id)#id",
		"com.example.api.FooQuery.constructor(name)",
		"com.example.api.FooQuery.constructor(name)#name",
		"com.example.api.FooQuery.search(q,limit)",
		"com.example.api.FooQuery.search(q,limit)#q",
		"com.example.api.FooQuery.search(q,limit)#limit",
		"com.example.api.FooQuery.search(q,limit).local(x)",
		"com.example.api.FooQuery.search(q,limit).local(x)#x",
		"com.example.api.FooQuery.search(q,limit).l",
		"com.example.api.FooQuery.size",
		"com.example.api.FooQuery.Companion",
		"com.example.api.FooQuery.Companion.create()",
		"com.example.api.FooQuery.Named",
		"com.example.api.FooQuery.E",
		"com.example.api.FooQuery.E.A",
		"com.example.api.String.ext(a)",
		"com.example.api.String.ext(a)#a",
		"com.example.api.Int.prop",
		"com.example.api.Alias",
		"com.example.api.anon",
	)
}

func TestTypedDeclarationKeys(t *testing.T) {
	tree, err := syntax.ParseFile([]byte("package com.example\n\nfun f(x: Int, vararg ys: List<String>) = x\n"))
	if err != nil {
		t.Fatal(err)
	}
	var keys []string
	for i := 0; i < tree.Len(); i++ {
		if k, ok := declarationKey(tree, syntax.NodeID(i), true); ok {
			keys = append(keys, k)
		}
	}
	eq(t, keys,
		"com.example.f(x:Int,vararg ys:List<String>)",
		"com.example.f(x:Int,vararg ys:List<String>)#x",
		"com.example.f(x:Int,vararg ys:List<String>)#ys")
}

func TestNormalizedTextIgnoresLayoutAndComments(t *testing.T) {
	a, _ := syntax.ParseFile([]byte("fun f(a: Int) = a + 1 // one\n"))
	b, _ := syntax.ParseFile([]byte("/** doc */\nfun f(\n    a: Int,\n) =\n    a+1\n"))
	c, _ := syntax.ParseFile([]byte("fun f(a: Int) = a + 2\n"))
	fun := func(t *syntax.Tree) syntax.NodeID { return child(t, syntax.RootNode, syntax.FUN) }
	if x, y := normalizedText(a, fun(a)), normalizedText(c, fun(c)); x == y {
		t.Errorf("a + 1 and a + 2 normalize to the same text %q", x)
	}
	// A trailing comma is a token: a change, if a harmless one.
	if x, y := normalizedText(a, fun(a)), normalizedText(b, fun(b)); x == y {
		t.Errorf("the trailing comma did not change the normalized text %q", x)
	}
	d, _ := syntax.ParseFile([]byte("/** doc */\nfun f(\n    a: Int\n) =\n    a  +  1\n"))
	if x, y := normalizedText(a, fun(a)), normalizedText(d, fun(d)); x != y {
		t.Errorf("layout and comments changed the normalized text: %q vs %q", x, y)
	}
}

const newChangedRules = `
rules:
  - id: NewFun
    message: new
    match:
      kind: FUN
      new: true
  - id: ChangedFun
    message: changed
    match:
      kind: FUN
      changed: true
  - id: KeptFun
    message: kept
    match:
      kind: FUN
      new: false
  - id: SameFun
    message: same
    match:
      kind: FUN
      changed: false
`

func TestBaseNewAndChangedMatchers(t *testing.T) {
	rules, err := ParseCustomRules(newChangedRules)
	if err != nil {
		t.Fatal(err)
	}
	head := "package com.example\n\nfun kept() = 1\nfun edited() = 3\nfun added() = 4\n"
	base := "package com.example\n\nfun kept() = 1\nfun edited() = 2\nfun removed() = 0\n"
	eq(t, mustLintWithBase(t, rules, baseOf(base), head),
		"3:1 KeptFun kept", "3:1 SameFun same",
		"4:1 ChangedFun changed", "4:1 KeptFun kept",
		"5:1 ChangedFun changed", "5:1 NewFun new")
	// A file the base does not have: every declaration is new.
	eq(t, mustLintWithBase(t, rules, &fakeBase{}, "fun a() = 1\n"), "1:1 ChangedFun changed", "1:1 NewFun new")
	// No base revision: new: and changed: match nothing, true or false.
	eq(t, mustLintWithBase(t, rules, nil, head))
	// A rule that uses them, even negated, reports nothing without a base revision.
	negated, err := ParseCustomRules("rules:\n  - id: NotNew\n    message: old\n    match:\n      kind: FUN\n      not: { new: true }\n  - id: NotChangedInside\n    message: x\n    match:\n      kind: VALUE_PARAMETER\n      not: { inside: { kind: FUN, changed: true } }\n")
	if err != nil {
		t.Fatal(err)
	}
	eq(t, mustLintWithBase(t, negated, nil, head))
	eq(t, mustLintWithBase(t, negated, baseOf(base), head), "3:1 NotNew old", "4:1 NotNew old")
}

func TestBaseIsReadOnlyWhenAsked(t *testing.T) {
	rules, err := ParseCustomRules("rules:\n  - id: NewClass\n    message: new\n    match:\n      kind: CLASS\n      new: true\n")
	if err != nil {
		t.Fatal(err)
	}
	rev := baseOf("fun f() = 1\n")
	eq(t, mustLintWithBase(t, rules, rev, "fun f() = 1\n"))
	if rev.reads != 0 {
		t.Errorf("a file without candidate nodes read the base %d times", rev.reads)
	}
	eq(t, mustLintWithBase(t, rules, rev, "class A\nclass B\n"), "1:1 NewClass new", "2:1 NewClass new")
	if rev.reads != 1 {
		t.Errorf("the base was read %d times for one file, want once", rev.reads)
	}
}

func TestBaseReadFailureFailsTheRun(t *testing.T) {
	rules, err := ParseCustomRules(newChangedRules)
	if err != nil {
		t.Fatal(err)
	}
	_, err = lintWithBase(t, rules, &fakeBase{err: errors.New("git exploded")}, "fun f() = 1\n")
	if err == nil || !strings.Contains(err.Error(), "git exploded") {
		t.Fatalf("got %v, want the base read failure", err)
	}
	_, paths := writeScripts(t, [2]string{"r.js", `export default { id: "R", visit: { FUN(node, ctx) { ctx.isNew(node); } } };`})
	scripts, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	_, err = lintWithBase(t, scripts, &fakeBase{err: errors.New("git exploded")}, "fun f() = 1\n")
	if err == nil || !strings.Contains(err.Error(), "git exploded") {
		t.Fatalf("got %v, want the base read failure", err)
	}
}

// WS-7 scenario 1: removing a parameter's default breaks callers that omit the argument.
const removedDefaultJS = `
export default {
  id: "RemovedParameterDefault",
  visit: {
    VALUE_PARAMETER(node, ctx) {
      const before = ctx.base?.find(node);
      if (before && hasDefault(before) && !hasDefault(node)) {
        ctx.report(node, "default removed from '" + node.name + "': callers that omit it break");
      }
    },
  },
};
const hasDefault = (p) => p.children.some((c) => c.kind === "EQ");
`

func TestBaseScenarioRemovedParameterDefault(t *testing.T) {
	_, paths := writeScripts(t, [2]string{"removedDefault.js", removedDefaultJS})
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	base := "package com.example.api\nclass FooQuery { fun search(q: String, limit: Int? = null): List<Foo> = TODO() }\n"
	head := "package com.example.api\nclass FooQuery { fun search(q: String, limit: Int?): List<Foo> = TODO() }\n"
	eq(t, mustLintWithBase(t, rules, baseOf(base), head), "2:40 RemovedParameterDefault default removed from 'limit': callers that omit it break")
	eq(t, mustLintWithBase(t, rules, baseOf(head), head))
	eq(t, mustLintWithBase(t, rules, baseOf(head), base))
	// No base revision, or a new file: ctx.base is null, nothing is reported.
	eq(t, mustLintWithBase(t, rules, nil, head))
	eq(t, mustLintWithBase(t, rules, &fakeBase{}, head))
}

// WS-7 scenario 2: new API may only use `= null` defaults; existing API is left alone.
const newAPIDefaultsRules = `
rules:
  - id: NewApiNullDefaults
    message: "new API: parameter defaults must be null"
    match:
      kind: VALUE_PARAMETER
      new: true
      regex: '='
      not:
        regex: '=\s*null$'
`

func TestBaseScenarioNewAPIOnly(t *testing.T) {
	rules, err := ParseCustomRules(newAPIDefaultsRules)
	if err != nil {
		t.Fatal(err)
	}
	base := "package com.example.api\nclass Api {\n    fun listFoos(page: Int = 1) = page\n}\n"
	head := "package com.example.api\nclass Api {\n    fun listFoos(page: Int = 1) = page\n    fun listBars(page: Int = 1) = page\n    fun listBazs(page: Int? = null) = page\n}\n"
	eq(t, mustLintWithBase(t, rules, baseOf(base), head), "4:18 NewApiNullDefaults new API: parameter defaults must be null")
	// WS-7 scenario 3: without a base revision the same rules report nothing.
	eq(t, mustLintWithBase(t, rules, nil, head))
}

func TestScriptBaseAPI(t *testing.T) {
	js := `
export default {
  id: "BaseApi",
  visit: {
    FUN(node, ctx) {
      const b = ctx.base;
      if (b === null) { ctx.report(node, "no base"); return; }
      const f = b.find(node);
      ctx.report(node, [b.file.path, b.file.packageName, b.file.root.kind, b.file.text.length,
        ctx.isNew(node), ctx.isChanged(node), f && f.kind, f && f.name, f && f.text,
        f && f.parent.kind, f && f.range.join("-"), f && f.children.map((c) => c.kind).join(" "),
        f && f.is("FUN"), f && f.equals(b.find(node))].join("|"));
    },
  },
};
`
	_, paths := writeScripts(t, [2]string{"baseApi.js", js})
	rules, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	base := "package com.example\n\nfun g() = 1\n"
	head := "package com.example\n\nfun g() = 2\nfun h() = 3\n"
	eq(t, mustLintWithBase(t, rules, baseOf(base), head),
		"3:1 BaseApi src/Test.kt|com.example|KT_FILE|33|false|true|FUN|g|fun g() = 1|KT_FILE|21-32|FUN_KEYWORD IDENTIFIER VALUE_PARAMETER_LIST EQ INTEGER_CONSTANT|true|true",
		"4:1 BaseApi src/Test.kt|com.example|KT_FILE|33|true|true||||||||")
	eq(t, mustLintWithBase(t, rules, nil, head), "3:1 BaseApi no base", "4:1 BaseApi no base")
	eq(t, mustLintWithBase(t, rules, &fakeBase{}, head), "3:1 BaseApi no base", "4:1 BaseApi no base")
	// isNew/isChanged without a base revision are false; find needs a node of the linted file.
	check := `export default { id: "R", visit: { FUN(node, ctx) { ctx.report(node, ctx.isNew(node) + " " + ctx.isChanged(node)); } } };`
	_, paths = writeScripts(t, [2]string{"r.js", check})
	if rules, err = loadScriptRules(paths, "custom"); err != nil {
		t.Fatal(err)
	}
	eq(t, mustLintWithBase(t, rules, nil, "fun f() = 1\n"), "1:1 R false false")
	bad := `export default { id: "R", visit: { FUN(node, ctx) { ctx.base.find(ctx.base.file.root); } } };`
	_, paths = writeScripts(t, [2]string{"r.js", bad})
	if rules, err = loadScriptRules(paths, "custom"); err != nil {
		t.Fatal(err)
	}
	if _, err := lintWithBase(t, rules, baseOf("fun f() = 1\n"), "fun f() = 1\n"); err == nil || !strings.Contains(err.Error(), "expected a node of the linted file") {
		t.Fatalf("got %v, want a TypeError", err)
	}
}

// Overloads with the same parameter names are told apart by their parameter types; a function
// without overloads keeps its identity when a parameter type changes.
func TestBaseOverloads(t *testing.T) {
	rules, err := ParseCustomRules(`
rules:
  - id: NewDecl
    message: new
    match:
      any: [{ kind: FUN }, { kind: VALUE_PARAMETER }]
      new: true
  - id: ChangedDecl
    message: changed
    match:
      any: [{ kind: FUN }, { kind: VALUE_PARAMETER }]
      changed: true
      new: false
`)
	if err != nil {
		t.Fatal(err)
	}
	base := "fun f(x: Int) = 1\nfun f(x: String) = 2\n"
	// The second overload's body changes: only it is changed, matched by its types.
	eq(t, mustLintWithBase(t, rules, baseOf(base), "fun f(x: Int) = 1\nfun f(x: String) = 3\n"), "2:1 ChangedDecl changed")
	eq(t, mustLintWithBase(t, rules, baseOf(base), "fun f(x: String) = 2\nfun f(x: Int) = 1\n"))
	// A third overload and its parameter are new.
	eq(t, mustLintWithBase(t, rules, baseOf(base), base+"fun f(x: Long) = 4\n"), "3:1 NewDecl new", "3:7 NewDecl new")
	// The base has one f(x): an overload added in the head is new, the original is unchanged.
	eq(t, mustLintWithBase(t, rules, baseOf("fun f(x: Int) = 1\n"), "fun f(x: Int) = 1\nfun f(x: String) = 2\n"), "2:1 NewDecl new", "2:7 NewDecl new")
	// No overloads: a changed parameter type is a change, not a new function.
	eq(t, mustLintWithBase(t, rules, baseOf("fun f(x: Int) = 1\n"), "fun f(x: Long) = 1\n"), "1:1 ChangedDecl changed", "1:7 ChangedDecl changed")
	// ctx.base.find returns the overload with the same types.
	_, paths := writeScripts(t, [2]string{"find.js", `export default { id: "Find", visit: { VALUE_PARAMETER(node, ctx) { ctx.report(node, ctx.base.find(node).parent.parent.text); } } };`})
	scripts, err := loadScriptRules(paths, "custom")
	if err != nil {
		t.Fatal(err)
	}
	eq(t, mustLintWithBase(t, scripts, baseOf(base), "fun f(x: String) = 9\nfun f(x: Int) = 8\n"),
		"1:7 Find fun f(x: String) = 2", "2:7 Find fun f(x: Int) = 1")
}
