//! HIR shape tests: each snippet's dump must contain the expected lines (see `dump.rs` for the
//! notation).

use ktrs_hir_builder::{build_file, hir_dump};
use ktrs_sema::hir::*;

fn dump(src: &str) -> String {
    let tree = ktrs_syntax::parse_file(src);
    hir_dump(&build_file(&tree, FileId::new(0)))
}

#[track_caller]
fn check(src: &str, expected: &[&str]) {
    let d = dump(src);
    for e in expected {
        assert!(d.contains(e), "missing `{e}` in:\n{d}");
    }
}

#[test]
fn for_loop_desugaring() {
    check(
        "fun f(xs: List<Int>) { for ((i, v) in xs) { if (i > 0) break } }",
        &[
            "final local val <iterator>: <implicit> = xs.iterator!op() [local]",
            "R|<iterator>|.hasNext!op()",
            "final local val <destruct>: <implicit> = R|<iterator>|.next!op() [local,for-loop-parameter]",
            "final local val i: <implicit> = R|<destruct>|.component1() [local]",
            "CMP(>, i.compareTo!op(0))",
        ],
    );
    let d = dump("fun f() { l@ for (x in y) { continue@l } }");
    let id = d.split("l@while#").nth(1).unwrap().split(' ').next().unwrap().to_string();
    assert!(d.contains(&format!("continue@<loop#{id}>")), "{d}");
}

#[test]
fn jump_errors() {
    check("fun f() { break; continue@x; while (true) { break@y } }", &[
        "break@<ERROR JumpOutsideLoop>",
        "continue@<ERROR JumpOutsideLoop>",
        "break@<ERROR NotLoopLabel>",
    ]);
}

#[test]
fn returns_and_labels() {
    check(
        "fun f() { xs.forEach { return@forEach }; xs.map l@{ return@l 1 }; run { return }; return@g; l2@ val x = 1; return@l2 }",
        &["^@forEach Unit", "^@l 1", "^@f Unit", "^@<ERROR UnresolvedLabel> Unit"],
    );
    check("fun f() = 1", &["fun f(): <implicit> {", "^@f 1"]);
    check("fun f() { val g = fun() { return } }", &["^@<anonymous> Unit"]);
}

#[test]
fn lambdas() {
    check("val a = { }", &["lambda {\n  ^@<anonymous> Unit\n}"]);
    check("val a = foo { x, (y, z) -> x }", &["foo(trailing foo@lambda x: <implicit>, <destruct>: <implicit> -> {", "final local val y: <implicit> = R|<destruct>|.component1() [local]"]);
    check("val a = foo(suspend { 1 })", &["suspend foo@lambda"]);
    check("val a = suspend { 1 }", &["suspend lambda"]);
}

#[test]
fn safe_calls_and_assignments() {
    check("fun f() { a?.b.c(); a?.b = 1; (a?.b).c; a[1] = 2; a[1] += 3; a += 1; a.b -= 2 }", &[
        "a?.{ $subj$.b }.c()",
        "a?.{ $subj$.b = 1 }",
        "a?.{ $subj$.b }.c",
        "a.set!op(1, 2)\n  Unit",
        "<indexed>a.get!op(1) += 3",
        "a += 1",
        "a.b -= 2",
    ]);
}

#[test]
fn increments() {
    check("fun f() { x++; --y; a?.b++; a[i]++ }", &[
        "<inc-postfix>(x)",
        "<dec-prefix>(y)",
        "a?.{ <inc-postfix>($subj$.b) }",
        "final local val <unary>: <implicit> = R|<array>|.get!op(R|<index_0>|) [local]",
        "R|<array>|.set!op(R|<index_0>|, R|<unary>|.inc!op())",
    ]);
}

#[test]
fn operators() {
    check("fun f() { a in b; a !in b; a..b; a ?: b; a == b; a !== b; !a; -a; -1; a < b; a && b; a foo b; a as? B; a is B; a!!; a + b }", &[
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
        "a.plus!op(b)",
    ]);
}

#[test]
fn literals_and_templates() {
    check("val a = 0x1F; val b = 1_000L; val c = 1u; val d = 1.5f; val e = 'x'; val f = 01; val g = 1_; val h = \"a${b}c\\n\"; val i = \"x\\ty\"; val j = 2147483648", &[
        "= 31\n", "= 1000L", "= 1u", "= 1.5f", "= 'x'", "<ERROR IntLiteralWithLeadingZeros", "<ERROR IllegalUnderscore",
        "<strcat>(\"a\", b, \"c\", \"\\n\")", "= \"x\\ty\"", "= 2147483648",
    ]);
}

#[test]
fn when_expressions() {
    check("fun f(x: Any) = when (x) { 1, 2 -> a; in r -> b; !is String -> c; else -> d }", &[
        "when ([ImplicitWhenSubject] final local val <when-subject>: <implicit> = x",
        "(($subj$ == 1) || ($subj$ == 2))",
        "r.contains!op($subj$)",
        "($subj$ !is String)",
        "else -> {",
    ]);
    check("fun f() { when { a -> 1; b, c -> 2 } }", &["(b || c) -> {"]);
}

#[test]
fn classes() {
    check("class A(val x: Int, y: Int) : B(y) { constructor() : this(1) }", &[
        "class:Class A : B",
        "primary-constructor(val x: Int, y: Int): R|A| : super<B>(y)",
        "val x: Int = R|x| [from-parameter]",
        "constructor(): R|A| : this<R|A|>(1)",
    ]);
    check("class A { class N; inner class I; companion object }", &[
        "class:Class A.N : <kotlin/Any>",
        "inner class:Class A.I",
        "companion class:Object A.Companion",
    ]);
    check("fun f() { class L { class M } }", &["class:Class <local>/L", "class:Class <local>/L.M"]);
    check("interface I", &["class:Interface I : <kotlin/Any>  {\n}"]);
    check("val o = object : I by d {}", &["object:Class <anonymous> : I", "field $$delegate_0: I = d"]);
}

#[test]
fn enums() {
    check("enum class E(val v: Int) { A(1), B(2) { fun g() {} }, C; fun f() {} }", &[
        "class:EnumClass E : R|kotlin/Enum<R|E|>|",
        "public final static enum entry A\n    = final local object:EnumEntry <anonymous> : R|E|",
        "super<R|E|>(1)",
        "public final static fun values(): R|kotlin/Array<R|E|>|",
        "public final static fun valueOf(value: R|kotlin/String|): R|E|",
        "public final static val entries: R|kotlin/enums/EnumEntries<R|E|>|",
    ]);
    // Entries without arguments of a class with a default constructor have no initializer.
    let d = dump("enum class E { A }");
    assert!(d.contains("enum entry A\n  public"), "{d}");
}

#[test]
fn data_classes() {
    check("data class D(val a: Int, var b: String)", &[
        "[DataClassMember] final operator fun component1(): Int",
        "[DataClassMember] final operator fun component2(): String",
        "[DataClassMember] final fun copy(a: Int = R|a|, b: String = R|b|): R|D|",
    ]);
}

#[test]
fn properties() {
    check("var p: Int = 1\n  get() = field\n  private set\nval q by lazy { 2 }\nval (x, y) = pair", &[
        "var p: Int = 1",
        "get(): Int {\n    ^@<get> field",
        "private set(value: Int): <kotlin/Unit> [default]",
        "val q: <implicit> by <delegate>(lazy(trailing lazy@lambda",
        "^@<get> D|q|.getValue!op(null, ::R|q|)",
        "[DestructuringDeclarationContainer] private final val <destruct>: <implicit> = pair",
        "public final val x: <implicit> = R|<destruct>|.component1()",
    ]);
    check("class C { var d by m }", &["D|d|.setValue!op(this#C, ::R|d|, R|<set-?>|)"]);
}

#[test]
fn types() {
    check("fun <T> f(a: suspend Int.(String) -> Unit, b: dynamic, c: T & Any, d: List<out T>?, e: Map<*, in T>, f: context(A) () -> Unit) where T : Comparable<T> {}", &[
        "<T : Comparable<T>>",
        "a: suspend Int.(String) -> <kotlin/Unit>".replace("<kotlin/Unit>", "Unit").as_str(),
        "b: dynamic",
        "c: (T & Any)",
        "d: List<out T>?",
        "e: Map<*, in T>",
        "f: context(A) () -> Unit",
    ]);
    // A constraint on an undeclared name adds no type parameter (`fillDanglingConstraintsTo`).
    check("fun <T> f() where X : Any {}", &["fun <T : <kotlin/Any?>> f()"]);
}

#[test]
fn calls() {
    check("fun f() { foo<Int>(1, x = 2, *a) { }; (x)(); x.(y)(1); x()(); a.b.c }", &[
        "foo<Int>(1, x = 2, *a, trailing foo@lambda",
        "x.invoke!implicit()",
        "y.invoke!implicit(x, 1)",
        "x().invoke!implicit()",
        "a.b.c",
    ]);
}

#[test]
fn annotations_and_file() {
    check("@file:JvmName(\"X\")\npackage p.q\nimport a.b.*\nimport c.D as E\n@A @get:B var x: Int = 1\nfun f(@param:C y: Int) {}", &[
        "FILE package p.q",
        "import a.b.*",
        "import c.D as E",
        "@File:JvmName(\"X\")",
        "@A var x: Int",
        "@PropertyGetter:B get(): Int [default]",
    ]);
}

#[test]
fn contracts() {
    let tree = ktrs_syntax::parse_file("fun f(x: Any?) { contract { returns() implies (x != null) }; println() }\nfun g() contract [returns()] {}");
    let file = build_file(&tree, FileId::new(0));
    let mut kinds = Vec::new();
    for d in &file.declarations {
        if let DeclKind::Function(f) = &file.decl(*d).kind {
            kinds.push(match f.contract.as_deref() {
                Some(ContractDescription::LegacyRaw { diagnostic, .. }) => format!("legacy {diagnostic:?}"),
                Some(ContractDescription::Raw { effects, .. }) => format!("raw {}", effects.len()),
                None => "none".into(),
            });
        }
    }
    assert_eq!(kinds, vec!["legacy None", "raw 1"]);
}

#[test]
fn bodies_are_separate_arenas() {
    let tree = ktrs_syntax::parse_file("fun f(a: Int = 1) { val x = 2 }\nval p = 3");
    let file = build_file(&tree, FileId::new(0));
    // Default value, function body and property initializer are three bodies.
    assert_eq!(file.bodies.len(), 3);
    let f = file.decl(file.declarations[0]);
    let DeclKind::Function(func) = &f.kind else { panic!() };
    let body = file.body(func.body.unwrap().body);
    assert!(body.decls.iter().any(|d| d.name.as_str() == "x"));
    // The return target of the body refers to the function in the file arena.
    let tree = ktrs_syntax::parse_file("fun f() { return }");
    let file = build_file(&tree, FileId::new(0));
    let body = file.body(ktrs_sema::hir::BodyId::new(0));
    let ret = body.exprs.iter().find_map(|e| match e.kind {
        ExprKind::Return { target, .. } => Some(target),
        _ => None,
    });
    assert_eq!(ret, Some(ReturnTarget::Function(DeclRef::File(file.declarations[0]))));
}

#[test]
fn sources_point_at_cst() {
    let src = "fun f() { for (x in xs) {} }";
    let tree = ktrs_syntax::parse_file(src);
    let file = build_file(&tree, FileId::new(0));
    let body = file.body(ktrs_sema::hir::BodyId::new(0));
    let it = body.decls.iter().find(|d| d.name.as_str() == "<iterator>").unwrap();
    assert_eq!(it.source.kind, SrcKind::Desugared(Desugaring::DesugaredForLoop));
    assert_eq!(tree.node_text(ktrs_syntax::NodeId(it.source.node.0)), "xs");
}

#[test]
fn malformed_input_does_not_panic() {
    for src in ["fun", "class A(", "val x = ", "fun f() { a.; b[; when { -> } }", "@", "enum class E { A(, }", "x++ ++", "fun f() = { (a?.)[1] += }"] {
        let _ = dump(src);
    }
}
