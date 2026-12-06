package lint

import (
	"strings"
	"testing"
)

func customRule(match string) string {
	return "rules:\n  - id: R\n    message: m\n    match: " + match + "\n"
}

func TestCustomDeclaredTypes(t *testing.T) {
	code := `package com.example.api

class OrderMutation {
    fun cancelOrder(id: String): Boolean = true
    fun cancelOrder2(id: String) = true
    fun tags(ids: List< String >): List<String>? = null
    val active: Boolean get() = true
    val flag get(): Boolean = true
}
class CreateOrderInput(val ids: List<String>, name: String?, var note: String?)
val callback: suspend (Int, String) -> Unit = { _, _ -> }`
	// Only written types: cancelOrder2 has none.
	eq(t, customSyntax(t, customRule("{ returnType: Boolean, inside: { kind: CLASS, name: 'Mutation$' } }"), "", code),
		"4:5 R m", "7:25 R m", "8:14 R m")
	// The whole written type must match, with whitespace normalized.
	eq(t, customSyntax(t, customRule("{ returnType: 'List<String>' }"), "", code))
	eq(t, customSyntax(t, customRule("{ returnType: 'List<String>\\??' }"), "", code), "6:5 R m")
	eq(t, customSyntax(t, customRule("{ parameterType: 'List<String>' }"), "", code), "6:14 R m", "10:24 R m")
	eq(t, customSyntax(t, customRule("{ parameterType: { text: '.*\\?' } }"), "", code), "10:47 R m", "10:62 R m")
	// Properties and constructor properties, not plain constructor parameters.
	eq(t, customSyntax(t, customRule("{ propertyType: '.*\\?' }"), "", code), "10:62 R m")
	eq(t, customSyntax(t, customRule("{ propertyType: 'suspend \\(Int, String\\) -> Unit' }"), "", code), "11:1 R m")
	// Type forms need types.
	rules, err := ParseCustomRules(customRule("{ returnType: { is: kotlin.Boolean } }"))
	if err != nil {
		t.Fatal(err)
	}
	if !rules[0].Meta.RequiresTypes {
		t.Error("returnType with a type predicate requires types")
	}
}

func TestCustomDefaultsAndArguments(t *testing.T) {
	code := `package com.example.api

data class SearchInput(val q: String? = null, val limit: Int = 20, val page: Int)
fun search(q: String = "") = q
val rule = Switch.of(Foo.A, Foo.B, Foo.C)
val ok = Switch.of(whenTrue = Foo.A, whenFalse = Foo.B, otherwise = Foo.C)
val mixed = Switch.of(Foo.A, whenFalse = Foo.B) { it }`
	eq(t, customSyntax(t, customRule("{ kind: VALUE_PARAMETER, directlyInside: { kind: CLASS, name: 'Input$' }, defaultValue: { not: { pattern: 'null' } } }"), "", code),
		"3:47 R m")
	eq(t, customSyntax(t, customRule("{ hasDefault: false, inside: { kind: CLASS } }"), "", code), "3:68 R m")
	eq(t, customSyntax(t, customRule("{ hasDefault: true }"), "", code), "3:24 R m", "3:47 R m", "4:12 R m")
	eq(t, customSyntax(t, customRule("{ kind: DOT_QUALIFIED_EXPRESSION, regex: '^Switch\\.of', argument: { named: false } }"), "", code), "5:12 R m", "7:13 R m")
	eq(t, customSyntax(t, customRule("{ pattern: 'Switch.of($$$)', not: { argument: { named: false } } }"), "", code), "6:10 R m")
	eq(t, customSyntax(t, customRule("{ argument: { name: whenFalse, value: { pattern: Foo.B } } }"), "", code), "6:17 R m", "7:20 R m")
	eq(t, customSyntax(t, customRule("{ argument: { index: 2, named: false, value: { kind: LAMBDA_EXPRESSION } } }"), "", code), "7:20 R m")
	eq(t, customSyntax(t, customRule("{ argument: { index: 2, value: { regex: C } } }"), "", code), "5:19 R m", "6:17 R m")
}

func TestCustomStringValue(t *testing.T) {
	code := `fun t() {
    test("注文をキャンセルできる") {}
    test("cancels an order") {}
    test("注文") {}
    test("order $id") {}
    test("""raw 注文""") {}
    val q = "a\"b\n"
}`
	rule := `{ kind: CALL_EXPRESSION, regex: '^test\b', argument: { index: 0, value: { not: { stringValue: '\p{Han}|\p{Hiragana}|\p{Katakana}' } } } }`
	eq(t, customSyntax(t, customRule(rule), "", code), "3:5 R m", "5:5 R m")
	eq(t, customSyntax(t, customRule(`{ stringValue: { regex: '^a"b\n$' } }`), "", code), "7:13 R m")
	// Templates never match, even when the text does.
	eq(t, customSyntax(t, customRule(`{ stringValue: '^order' }`), "", code))
}

func TestCustomDirectParentAndChild(t *testing.T) {
	code := `class A {
    val x = 1
    fun f() {
        val y = 2
        if (true) { val z = 3 }
        run { val w = 4 }
    }
    class B(val p: Int)
}`
	eq(t, customSyntax(t, customRule("{ kind: PROPERTY, directlyInside: { kind: FUN } }"), "", code), "4:9 R m")
	eq(t, customSyntax(t, customRule("{ kind: PROPERTY, directlyInside: { kind: CLASS } }"), "", code), "2:5 R m")
	eq(t, customSyntax(t, customRule("{ kind: PROPERTY, directlyInside: { kind: LAMBDA_EXPRESSION } }"), "", code), "6:15 R m")
	eq(t, customSyntax(t, customRule("{ kind: VALUE_PARAMETER, directlyInside: { kind: CLASS, name: '^B$' } }"), "", code), "8:13 R m")
	eq(t, customSyntax(t, customRule("{ kind: CLASS, child: { kind: VALUE_PARAMETER } }"), "", code), "8:5 R m")
	eq(t, customSyntax(t, customRule("{ kind: CLASS, child: { kind: FUN } }"), "", code), "1:1 R m")
	eq(t, customSyntax(t, customRule("{ kind: FUN, child: { kind: PROPERTY, name: z } }"), "", code))
}

func TestCustomInsideLoop(t *testing.T) {
	code := `package com.example.repo

fun saveAll(rows: List<Row>) = rows.forEach { Items.insert(it) }
fun saveOne(row: Row) = Items.insert(row)
fun loops(rows: List<Row>) {
    for (r in Items.insert(rows)) { Items.insert(r) }
    while (Items.insert(rows)) {}
    do { Items.insert(rows) } while (false)
    rows.map(fun(r: Row) = Items.insert(r))
    rows.map label@{ Items.insert(it) }
    run { Items.insert(rows) }
    for (r in rows) {
        fun local() = Items.insert(r)
        val o = object { fun g() = Items.insert(r) }
        launch { Items.insert(r) }
    }
    rows.chunked(2).forEach { chunk -> Items.batchInsert(chunk) }
}`
	eq(t, customSyntax(t, customRule("{ pattern: 'Items.insert($$$)', insideLoop: true }"), "", code),
		"3:47 R m", "6:37 R m", "7:12 R m", "8:10 R m", "9:28 R m", "10:22 R m", "15:18 R m")
	eq(t, customSyntax(t, customRule("{ pattern: 'Items.insert($$$)', insideLoop: false }"), "", code),
		"4:25 R m", "6:15 R m", "11:11 R m", "13:23 R m", "14:36 R m")
	eq(t, customSyntax(t, customRule("{ pattern: 'Items.$_($$$)', insideLoop: { functions: [run] } }"), "", code),
		"6:37 R m", "7:12 R m", "8:10 R m", "11:11 R m", "15:18 R m")
	rules, err := ParseCustomRules(customRule("{ kind: CALL_EXPRESSION, insideLoop: true }"))
	if err != nil {
		t.Fatal(err)
	}
	if rules[0].Meta.RequiresTypes {
		t.Error("insideLoop works without types")
	}
}

func TestCustomSupertype(t *testing.T) {
	code := `interface Repository<T>
abstract class BaseRepository : Repository<String>
class UserRepository : BaseRepository(), java.io.Serializable
object Registry : Repository<Int>
class Plain`
	eq(t, customSyntax(t, customRule("{ supertype: 'Repository<.*>' }"), "", code), "2:1 R m", "4:1 R m")
	eq(t, customSyntax(t, customRule("{ supertype: BaseRepository }"), "", code), "3:1 R m")
	eq(t, customSyntax(t, customRule("{ kind: CLASS, supertype: '.*Serializable' }"), "", code), "3:1 R m")
	eq(t, customSyntax(t, customRule("{ supertype: Repository }"), "", code))
}

func TestCustomRegexDialectErrors(t *testing.T) {
	for match, want := range map[string]string{
		"{ kind: FUN, regex: 'foo(?!bar)' }":        "lookahead is not supported (RE2",
		"{ kind: FUN, name: '(?<=get)Name' }":       "lookbehind is not supported (RE2",
		"{ kind: FUN, regex: '(a)\\1' }":            "a backreference is not supported (RE2",
		"{ stringValue: '\\p{IsHan}' }":             "a Java Unicode class name",
		"{ kind: CLASS, supertype: 'a++' }":         "a possessive quantifier is not supported",
		"{ returnType: '(?>a)' }":                   "an atomic group is not supported",
		"{ kind: FUN, regex: '[' }":                 "missing closing ]",
		"{ returnType: { txt: a } }":                "unknown `returnType` key `txt`",
		"{ returnType: {} }":                        "needs `text` or a type predicate",
		"{ kind: CALL_EXPRESSION, argument: x }":    "`argument` must be a mapping",
		"{ argument: { nmae: x } }":                 "unknown argument predicate `nmae`",
		"{ kind: FUN, insideLoop: yes }":            "`insideLoop` must be true, false or a mapping",
		"{ hasDefault: 1 }":                         "`hasDefault` must be true or false",
		"{ stringValue: { regx: a } }":              "`stringValue` must be a regex",
		"{ kind: FUN, insideLoop: { funcs: [a] } }": "unknown insideLoop key `funcs`",
	} {
		_, err := ParseCustomRules(customRule(match))
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%s: %v, want %q", match, err, want)
		}
	}
	// The Java script class names the error explains have RE2 spellings.
	_, err := ParseCustomRules(customRule("{ stringValue: '\\p{IsHan}' }"))
	if err == nil || !strings.Contains(err.Error(), "a Java Unicode class name is not supported") || !strings.Contains(err.Error(), `\p{Han}`) {
		t.Errorf("IsHan: %v", err)
	}
}

// `any` visits the union of its alternatives' kinds, call-like alternatives included; inside
// `all`, a pattern's kind still wins over the call-like default.
func TestCustomAnyUnionsKinds(t *testing.T) {
	code := "fun f() {\n    g(\"x\")\n    a.b(x = 1)\n}"
	eq(t, customSyntax(t, customRule(`{ any: [{ argument: { index: 0, value: { stringValue: '^x$' } } }, { stringValue: { regex: '^x$' } }] }`), "", code),
		"2:5 R m", "2:7 R m")
	eq(t, customSyntax(t, customRule(`{ pattern: 'a.b($$$)', any: [{ argument: { named: true } }, { argument: { index: 1 } }] }`), "", code), "3:5 R m")
	eq(t, customSyntax(t, customRule(`{ any: [{ argument: { named: true } }, { kind: DOT_QUALIFIED_EXPRESSION }] }`), "", code), "3:5 R m", "3:7 R m")
}

// insideLoop runs without types and asks for them when the task has a classpath.
func TestCustomInsideLoopUsesTypes(t *testing.T) {
	for _, match := range []string{
		"{ kind: CALL_EXPRESSION, insideLoop: { callees: [a.*] } }",
		"{ kind: CALL_EXPRESSION, not: { insideLoop: true } }",
		"{ argument: { value: { insideLoop: true } } }",
	} {
		rules, err := ParseCustomRules(customRule(match))
		if err != nil {
			t.Fatal(err)
		}
		if m := rules[0].Meta; m.RequiresTypes || !m.UsesTypes {
			t.Errorf("%s: RequiresTypes %v UsesTypes %v", match, m.RequiresTypes, m.UsesTypes)
		}
		cfg, err := ParseConfig("")
		if err != nil {
			t.Fatal(err)
		}
		e, err := NewEngineWithTypes(nil, cfg, "/project")
		if err != nil {
			t.Fatal(err)
		}
		if err := e.AddCustomRules(rules, cfg); err != nil {
			t.Fatal(err)
		}
		if e.TypeAwareRuleCount() != 1 {
			t.Errorf("%s: not type-aware", match)
		}
	}
}

// Escapes and character classes are skipped when looking for an unsupported construct.
func TestCustomRegexDialectScan(t *testing.T) {
	for re, want := range map[string]string{
		`\\1[`:        "missing closing ]",
		`\\\1`:        "a backreference",
		`[(?=]x[`:     "missing closing ]",
		`\(?=x\)[`:    "missing closing ]",
		`\*++`:        "a possessive quantifier",
		`[\p{IsHan}]`: "a Java Unicode class name",
	} {
		_, err := ParseCustomRules(customRule("{ kind: FUN, regex: '" + re + "' }"))
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%s: %v, want %q", re, err, want)
		}
	}
}

// `\uXXXX` escapes are UTF-16 code units: surrogate pairs decode to one character.
func TestCustomStringValueSurrogates(t *testing.T) {
	code := "val a = \"\\uD83D\\uDE00\"\nval b = \"\\uD83Dx\"\nval c = \"\\uDE00\\uD83D\"\nval d = \"\\u00e9\""
	eq(t, customSyntax(t, customRule(`{ stringValue: '^😀$' }`), "", code), "1:9 R m")
	eq(t, customSyntax(t, customRule(`{ stringValue: '^\x{FFFD}x$' }`), "", code), "2:9 R m")
	eq(t, customSyntax(t, customRule(`{ stringValue: '^\x{FFFD}\x{FFFD}$' }`), "", code), "3:9 R m")
	eq(t, customSyntax(t, customRule(`{ stringValue: '^é$' }`), "", code), "4:9 R m")
}
