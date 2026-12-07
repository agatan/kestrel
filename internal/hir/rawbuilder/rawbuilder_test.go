package rawbuilder

// Port of crates/kestrel_hir_builder/tests/hir.rs: each snippet's dump must contain the expected
// lines (see dump.go for the notation).

import (
	"strings"
	"testing"
	"time"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

func parseKt(t *testing.T, src string) *syntax.Tree {
	t.Helper()
	var p syntax.Parser
	var tree syntax.Tree
	if err := p.ParseInto(&tree, []byte(src), syntax.EntryFor("a.kt")); err != nil {
		t.Fatal(err)
	}
	return &tree
}

func dumpOf(t *testing.T, src string) string {
	t.Helper()
	return Dump(BuildFile(parseKt(t, src), sema.FileIdOf(0)))
}

func check(t *testing.T, src string, expected ...string) {
	t.Helper()
	d := dumpOf(t, src)
	for _, e := range expected {
		if !strings.Contains(d, e) {
			t.Errorf("missing %q in:\n%s", e, d)
		}
	}
}

func TestHIRShapes(t *testing.T) {
	check(t, "fun f(xs: List<Int>) { for ((i, v) in xs) { if (i > 0) break } }",
		"final local val <iterator>: <implicit> = xs.iterator!op() [local]",
		"R|<iterator>|.hasNext!op()",
		"final local val <destruct>: <implicit> = R|<iterator>|.next!op() [local,for-loop-parameter]",
		"final local val i: <implicit> = R|<destruct>|.component1() [local]",
		"CMP(>, i.compareTo!op(0))")
	check(t, "fun f() { break; continue@x; while (true) { break@y } }",
		"break@<ERROR JumpOutsideLoop>",
		"continue@<ERROR JumpOutsideLoop>",
		"break@<ERROR NotLoopLabel>")
	check(t, "fun f() { xs.forEach { return@forEach }; xs.map l@{ return@l 1 }; run { return }; return@g; l2@ val x = 1; return@l2 }",
		"^@forEach Unit",
		"^@l 1",
		"^@f Unit",
		"^@<ERROR UnresolvedLabel> Unit")
	check(t, "fun f() = 1",
		"fun f(): <implicit> {",
		"^@f 1")
	check(t, "fun f() { val g = fun() { return } }",
		"^@<anonymous> Unit")
	check(t, "val a = { }",
		"lambda {\n  ^@<anonymous> Unit\n}")
	check(t, "val a = foo { x, (y, z) -> x }",
		"foo(trailing foo@lambda x: <implicit>, <destruct>: <implicit> -> {",
		"final local val y: <implicit> = R|<destruct>|.component1() [local]")
	check(t, "val a = foo(suspend { 1 })",
		"suspend foo@lambda")
	check(t, "val a = suspend { 1 }",
		"suspend lambda")
	check(t, "fun f() { a?.b.c(); a?.b = 1; (a?.b).c; a[1] = 2; a[1] += 3; a += 1; a.b -= 2 }",
		"a?.{ $subj$.b }.c()",
		"a?.{ $subj$.b = 1 }",
		"a?.{ $subj$.b }.c",
		"a.set!op(1, 2)\n  Unit",
		"<indexed>a.get!op(1) += 3",
		"a += 1",
		"a.b -= 2")
	check(t, "fun f() { x++; --y; a?.b++; a[i]++ }",
		"<inc-postfix>(x)",
		"<dec-prefix>(y)",
		"a?.{ <inc-postfix>($subj$.b) }",
		"final local val <unary>: <implicit> = R|<array>|.get!op(R|<index_0>|) [local]",
		"R|<array>|.set!op(R|<index_0>|, R|<unary>|.inc!op())")
	check(t, "fun f() { a in b; a !in b; a..b; a ?: b; a == b; a !== b; !a; -a; -1; a < b; a && b; a foo b; a as? B; a is B; a!!; a + b }",
		"b.contains!op(a)",
		"b.contains!op(a).not!op()",
		"a.rangeTo!op(b)",
		"(a ?: b)",
		"(a == b)",
		"(a !== b)",
		"a.not!op()",
		"a.unaryMinus!op()",
		"\n  -1\n",
		"CMP(<, a.compareTo!op(b))",
		"(a && b)",
		"a.foo!infix(b)",
		"(a as? B)",
		"(a is B)",
		"a!!",
		"a.plus!op(b)")
	check(t, "val a = 0x1F; val b = 1_000L; val c = 1u; val d = 1.5f; val e = 'x'; val f = 01; val g = 1_; val h = \"a${b}c\\n\"; val i = \"x\\ty\"; val j = 2147483648",
		"= 31\n",
		"= 1000L",
		"= 1u",
		"= 1.5f",
		"= 'x'",
		"<ERROR IntLiteralWithLeadingZeros",
		"<ERROR IllegalUnderscore",
		"<strcat>(\"a\", b, \"c\", \"\\n\")",
		"= \"x\\ty\"",
		"= 2147483648")
	check(t, "fun f(x: Any) = when (x) { 1, 2 -> a; in r -> b; !is String -> c; else -> d }",
		"when ([ImplicitWhenSubject] final local val <when-subject>: <implicit> = x",
		"(($subj$ == 1) || ($subj$ == 2))",
		"r.contains!op($subj$)",
		"($subj$ !is String)",
		"else -> {")
	check(t, "fun f() { when { a -> 1; b, c -> 2 } }",
		"(b || c) -> {")
	check(t, "class A(val x: Int, y: Int) : B(y) { constructor() : this(1) }",
		"class:Class A : B",
		"primary-constructor(val x: Int, y: Int): R|A| : super<B>(y)",
		"val x: Int = R|x| [from-parameter]",
		"constructor(): R|A| : this<R|A|>(1)")
	check(t, "class A { class N; inner class I; companion object }",
		"class:Class A.N : <kotlin/Any>",
		"inner class:Class A.I",
		"companion class:Object A.Companion")
	check(t, "fun f() { class L { class M } }",
		"class:Class <local>/L",
		"class:Class <local>/L.M")
	check(t, "interface I",
		"class:Interface I : <kotlin/Any>  {\n}")
	check(t, "val o = object : I by d {}",
		"object:Class <anonymous> : I",
		"field $$delegate_0: I = d")
	check(t, "enum class E(val v: Int) { A(1), B(2) { fun g() {} }, C; fun f() {} }",
		"class:EnumClass E : R|kotlin/Enum<R|E|>|",
		"public final static enum entry A\n    = final local object:EnumEntry <anonymous> : R|E|",
		"super<R|E|>(1)",
		"public final static fun values(): R|kotlin/Array<R|E|>|",
		"public final static fun valueOf(value: R|kotlin/String|): R|E|",
		"public final static val entries: R|kotlin/enums/EnumEntries<R|E|>|")
	check(t, "data class D(val a: Int, var b: String)",
		"[DataClassMember] final operator fun component1(): Int",
		"[DataClassMember] final operator fun component2(): String",
		"[DataClassMember] final fun copy(a: Int = R|a|, b: String = R|b|): R|D|")
	check(t, "var p: Int = 1\n  get() = field\n  private set\nval q by lazy { 2 }\nval (x, y) = pair",
		"var p: Int = 1",
		"get(): Int {\n    ^@<get> field",
		"private set(value: Int): <kotlin/Unit> [default]",
		"val q: <implicit> by <delegate>(lazy(trailing lazy@lambda",
		"^@<get> D|q|.getValue!op(null, ::R|q|)",
		"[DestructuringDeclarationContainer] private final val <destruct>: <implicit> = pair",
		"public final val x: <implicit> = R|<destruct>|.component1()")
	check(t, "class C { var d by m }",
		"D|d|.setValue!op(this#C, ::R|d|, R|<set-?>|)")
	check(t, "fun <T> f(a: suspend Int.(String) -> Unit, b: dynamic, c: T & Any, d: List<out T>?, e: Map<*, in T>, f: context(A) () -> Unit) where T : Comparable<T> {}",
		"<T : Comparable<T>>",
		"a: suspend Int.(String) -> Unit",
		"b: dynamic",
		"c: (T & Any)",
		"d: List<out T>?",
		"e: Map<*, in T>",
		"f: context(A) () -> Unit")
	check(t, "fun <T> f() where X : Any {}",
		"fun <T : <kotlin/Any?>> f()")
	check(t, "fun f() { foo<Int>(1, x = 2, *a) { }; (x)(); x.(y)(1); x()(); a.b.c }",
		"foo<Int>(1, x = 2, *a, trailing foo@lambda",
		"x.invoke!implicit()",
		"y.invoke!implicit(x, 1)",
		"x().invoke!implicit()",
		"a.b.c")
	check(t, "@file:JvmName(\"X\")\npackage p.q\nimport a.b.*\nimport c.D as E\n@A @get:B var x: Int = 1\nfun f(@param:C y: Int) {}",
		"FILE package p.q",
		"import a.b.*",
		"import c.D as E",
		"@File:JvmName(\"X\")",
		"@A var x: Int",
		"@PropertyGetter:B get(): Int [default]")
}

func TestLoopTargetsNameTheLoop(t *testing.T) {
	d := dumpOf(t, "fun f() { l@ for (x in y) { continue@l } }")
	_, rest, ok := strings.Cut(d, "l@while#")
	id, _, _ := strings.Cut(rest, " ")
	if !ok || !strings.Contains(d, "continue@<loop#"+id+">") {
		t.Errorf("%s", d)
	}
}

func TestEnumEntryWithoutArguments(t *testing.T) {
	// Entries without arguments of a class with a default constructor have no initializer.
	if d := dumpOf(t, "enum class E { A }"); !strings.Contains(d, "enum entry A\n  public") {
		t.Errorf("%s", d)
	}
}

func TestContracts(t *testing.T) {
	file := BuildFile(parseKt(t, "fun f(x: Any?) { contract { returns() implies (x != null) }; println() }\nfun g() contract [returns()] {}"), sema.FileIdOf(0))
	var kinds []string
	for _, d := range file.Declarations {
		f, ok := file.Arena.Decl(d).Kind.(*hir.FunctionDecl)
		if !ok {
			continue
		}
		switch c := f.Contract; {
		case c == nil:
			kinds = append(kinds, "none")
		case c.IsLegacy && !c.HasDiagnostic:
			kinds = append(kinds, "legacy None")
		case c.IsLegacy:
			kinds = append(kinds, "legacy "+c.Diagnostic.String())
		default:
			kinds = append(kinds, "raw "+itoa(len(c.Effects)))
		}
	}
	if strings.Join(kinds, ",") != "legacy None,raw 1" {
		t.Errorf("%v", kinds)
	}
}

func TestBodiesAreSeparateArenas(t *testing.T) {
	file := BuildFile(parseKt(t, "fun f(a: Int = 1) { val x = 2 }\nval p = 3"), sema.FileIdOf(0))
	// Default value, function body and property initializer are three bodies.
	if len(file.Bodies) != 3 {
		t.Fatalf("%d bodies", len(file.Bodies))
	}
	f := file.Arena.Decl(file.Declarations[0]).Kind.(*hir.FunctionDecl)
	found := false
	for _, d := range file.Body(f.Body.Body).Decls {
		if d.Name.String() == "x" {
			found = true
		}
	}
	if !found {
		t.Error("local x not in the body arena")
	}
	// The return target of the body refers to the function in the file arena.
	file = BuildFile(parseKt(t, "fun f() { return }"), sema.FileIdOf(0))
	var target *hir.ReturnTarget
	for _, e := range file.Body(sema.BodyIdOf(0)).Exprs {
		if r, ok := e.Kind.(*hir.Return); ok {
			target = &r.Target
			break
		}
	}
	if target == nil || target.Kind != hir.ReturnFunction || target.Function != hir.FileRef(file.Declarations[0]) {
		t.Errorf("%+v", target)
	}
}

func TestSourcesPointAtCST(t *testing.T) {
	tree := parseKt(t, "fun f() { for (x in xs) {} }")
	file := BuildFile(tree, sema.FileIdOf(0))
	for _, d := range file.Body(sema.BodyIdOf(0)).Decls {
		if d.Name.String() != "<iterator>" {
			continue
		}
		if !d.Source.IsDesugared(sema.DDesugaredForLoop) || tree.Str(syntax.NodeID(d.Source.Src)) != "xs" {
			t.Errorf("%+v", d.Source)
		}
		return
	}
	t.Error("no <iterator>")
}

func TestMalformedInputDoesNotPanic(t *testing.T) {
	for _, src := range []string{"fun", "class A(", "val x = ", "fun f() { a.; b[; when { -> } }", "@", "enum class E { A(, }", "x++ ++", "fun f() = { (a?.)[1] += }"} {
		dumpOf(t, src)
	}
}

// Port of the literal unit tests of crates/kestrel_hir_builder/src/literals.rs.
func TestNumbersAndCharacters(t *testing.T) {
	for _, c := range []struct {
		text  string
		float bool
		kind  numberKind
		i     int64
		f     float64
		ok    bool
	}{{"1_000", false, numLong, 1000, 0, true}, {"0xFF", false, numLong, 255, 0, true}, {"0b101L", false, numLong, 5, 0, true},
		{"0xFFFF_FFFF_FFFF_FFFFuL", false, numLong, -1, 0, true}, {"9223372036854775808", false, numLong, 0, 0, false},
		{"1.5f", true, numFloat, 0, 1.5, true}, {"1e3", true, numDouble, 0, 1000, true}, {".5", true, numDouble, 0, 0.5, true}} {
		n, ok := parseNumericLiteral(c.text, c.float)
		if ok != c.ok || (ok && (n.kind != c.kind || n.i != c.i || n.f != c.f)) {
			t.Errorf("%s: %+v %v", c.text, n, ok)
		}
	}
	for text, want := range map[string]bool{"1_": true, "0x_1": true, "1_0L": false} {
		if hasIllegallyPositionedUnderscore(text, false) != want {
			t.Errorf("%s", text)
		}
	}
	for text, want := range map[string]bool{"1_.0": true, "1.0_e5": true, "1_0.0_1e1_0f": false} {
		if hasIllegallyPositionedUnderscore(text, true) != want {
			t.Errorf("%s", text)
		}
	}
	if !hasLeadingZeros("01") || hasLeadingZeros("0") {
		t.Error("leading zeros")
	}
	for text, want := range map[string]int64{`'a'`: 'a', `'\n'`: '\n', `'\u0041'`: 0x41} {
		if c, _, ok := parseCharacter(text); !ok || int64(c) != want {
			t.Errorf("%s: %d", text, c)
		}
	}
	for text, want := range map[string]hir.DiagnosticKind{`''`: hir.DiagEmptyCharacterLiteral, `'ab'`: hir.DiagTooManyCharactersInCharacterLiteral,
		`'\q'`: hir.DiagIllegalEscape, "'\U0001F600'": hir.DiagTooManyCharactersInCharacterLiteral} {
		if _, d, ok := parseCharacter(text); ok || d != want {
			t.Errorf("%s: %v", text, d)
		}
	}
}

// A `+` chain that does not fold is checked once per chain, not once per operand.
func TestLongNonConcatenationChainIsLinear(t *testing.T) {
	check(t, `val v = "a" + "b" + x + "c"`, `<strcat folded>("a", "b").plus!op(x).plus!op("c")`)
	src := "val v = x" + strings.Repeat(` + "s"`, 20000)
	start := time.Now()
	dumpOf(t, src)
	// Generous for a loaded CI runner; quadratic work takes far longer.
	if e := time.Since(start); e > 10*time.Second {
		t.Errorf("a chain of 20000 operands took %v", e)
	}
}
