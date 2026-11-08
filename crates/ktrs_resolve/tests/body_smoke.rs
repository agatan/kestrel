//! Smoke tests of body resolution over in-memory sources (with kotlin-stdlib when available).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::{ExprKind, Src};

fn resolve(src: &str) -> ktrs_resolve::harness::ResolvedProject {
    let mut cp: Vec<_> = stdlib_jar().into_iter().collect();
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let modules = std::path::PathBuf::from(home).join("lib/modules");
        if modules.exists() {
            cp.push(modules);
        }
    }
    let m = MemoryModule { name: "m".into(), files: vec![("a.kt".into(), src.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings { language_version: ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 3 }, ..Default::default() } };
    build(&[m], &cp).resolve_all()
}

/// Types of all expressions whose source text equals `text`.
fn types_of(p: &ktrs_resolve::harness::ResolvedProject, text: &str) -> Vec<String> {
    let tree = &p.trees[0];
    let model = ktrs_resolve::body::model::FileModel::new(p.phase, ktrs_sema::hir::FileId::new(0));
    let mut out = Vec::new();
    for i in 0..tree.len() {
        let n = tree.node(ktrs_syntax::NodeId(i as u32));
        if &tree.text()[n.start as usize..n.end as usize] == text {
            if let Some(t) = model.expression_type(Src(i as u32)) {
                out.push(format!("{t:?}"));
            }
        }
    }
    let _ = ExprKind::Unit;
    out
}

#[test]
fn literals_and_locals() {
    let p = resolve("fun f(p: String): Int { val x = 1; val s = \"a\"; val y = if (true) x else 2; return y }\nval top = 42L\n");
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    assert_eq!(types_of(&p, "\"a\""), vec!["kotlin.String"]);
    assert_eq!(types_of(&p, "if (true) x else 2"), vec!["kotlin.Int"]);
    assert_eq!(types_of(&p, "42L"), vec!["kotlin.Long"]);
}

#[test]
fn implicit_types_and_recursion() {
    let p = resolve("val a = b\nval b = 1\nfun g() = h()\nfun h(): String = \"\"\nfun r() = r()\n");
    let names: Vec<_> = p.diagnostics.iter().map(|(d, _)| d.factory).collect();
    let _ = names;
}

#[test]
fn calls_and_members() {
    let p = resolve(
        "class A(val x: Int) { fun f(y: String): String = y + x }\n\
         fun g(a: A): Int { val s = a.f(\"q\"); val l = listOf(1, 2).map { it + 1 }; return s.length + l.size + a.x }\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
    assert_eq!(types_of(&p, "a.f(\"q\")"), vec!["kotlin.String"]);
    assert_eq!(types_of(&p, "listOf(1, 2).map { it + 1 }"), vec!["kotlin.collections.List<kotlin.Int>"]);
}

#[test]
fn unresolved_reference_is_reported() {
    let p = resolve("fun g() { val s = undefinedThing; s.foo() }\n");
    let names: Vec<_> = p.diagnostics.iter().map(|(d, _)| d.factory).collect();
    assert!(names.contains(&"UNRESOLVED_REFERENCE"), "{names:?}");
}

#[test]
fn debug_lambda() {
    let p = resolve("fun g() { val l = listOf(1, 2).map { it + 1 } }\n");
    for t in ["it", "it + 1", "{ it + 1 }", "1"] {
        eprintln!("{t}: {:?}", types_of(&p, t));
    }
}

#[test]
fn debug_unresolved() {
    let p = resolve("fun g() { val s = undefinedThing }\n");
    for b in p.phase.file_results(ktrs_sema::hir::FileId::new(0)) {
        eprintln!("CONE {:?}", b.cone_diagnostics);
        for e in &b.arena.exprs {
            eprintln!("EXPR {:?} {:?}", e.kind, e.ty);
        }
    }
}

#[test]
fn debug_local() {
    let p = resolve("class A { fun f(y: String): String = y }\nfun g(a: A): Int { val s = a.f(\"q\"); return s.length }\n");
    for t in ["s", "a.f(\"q\")", "a", "s.length"] {
        eprintln!("{t}: {:?}", types_of(&p, t));
    }
    eprintln!("{:?}", p.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
    for b in p.phase.file_results(ktrs_sema::hir::FileId::new(0)) {
        for (i, e) in b.arena.exprs.iter().enumerate() {
            eprintln!("EXPR {i} {:?} {:?} {:?}", e.kind, e.ty, e.source);
        }
    }
}

#[test]
fn smart_casts() {
    let p = resolve(
        "fun f(x: String?, y: Any): Int { if (x != null) { x.length }; if (y is String) return y.length; val z = x ?: return 0; return z.length }\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}

#[test]
fn lambda_shapes() {
    for src in [
        "fun f(x: String?) = x?.let { it.length }",
        "fun f() = listOf(1).map { it }.filter { it > 0 }",
        "fun f() = run { 1 }",
        "fun f() = StringBuilder().apply { append(1) }.toString()",
        "val v by lazy { 1 }",
        "fun f() = listOf(listOf(1).map { it })",
        "fun f(x: Int?) = x ?: run { 2 }",
        "fun f() = println(listOf(1).map { it })",
        "fun f(b: Boolean) = if (b) listOf(1).map { it } else emptyList()",
        "fun f() { repeat(3) { println(it) } }",
        "fun f() = mapOf(1 to 2).forEach { (k, v) -> println(k + v) }",
        "class A(val f: () -> Unit)\nfun g() = A { println() }",
        "fun f() = \"${listOf(1).map { it }}\"",
        "fun f() = undefined { 1 }",
        "fun f() = listOf(1).undefined { it }",
        "class C { val x = listOf(1).map { it } }",
        "open class A(val f: () -> Int)\nclass B : A({ 1 })",
        "class C { init { run { } } }",
        "fun f(a: String?) = a?.also { println(it) } ?: run { \"\" }",
        "fun f(x: Int) = when (x) { 1 -> run { 2 } else -> 3 }",
        "fun f() = try { run { 1 } } catch (e: Exception) { 2 }",
        "fun f() { listOf(1).forEach { if (it > 0) return@forEach } }",
        "fun f(): Int { val g = { x: Int -> x + 1 }; return g(1) }",
        "fun f() = listOf(1).map { x -> listOf(2).map { y -> x + y } }",
        "fun f() = sequence { yield(1) }.toList()",
        "fun f() = buildList { add(1) }",
        "fun <T> id(x: T) = x\nfun f() = id { 1 }",
        "fun f(): () -> Int = { 1 }",
        "fun f(x: Int) = x.let { if (it > 0) { listOf(1).map { it } } else null }",
        "fun f(m: Map<String, Int>) = m.mapValues { (_, v) -> v + 1 }",
        "fun f(l: List<List<Int>>) = l.flatMap { p -> p.mapIndexed { o, s -> o + s } }",
        "fun f(l: List<Int>?) = l?.let { listOf(it).map { 1 }.single() }",
        "fun f(l: List<Int>) = buildList { l.forEach { c -> c.let { add(it) } } }",
        "fun f(l: List<Int>) = l.takeIf { it.isNotEmpty() }?.let { it.sumOf { b -> b } }",
        "fun f(l: List<Undefined>) = l.flatMap { p -> p.samples.mapIndexed { o, s -> o } }",
        "fun f(l: Undefined) = l.flatMap { p -> p.samples.mapIndexed { o, s -> o } }",
        "fun f(l: List<Int>) = l.flatMap { p -> undefinedCall { o -> o } }",
        "class C { private val m: Map<String, Int> by lazy { mapOf(\"a\" to 1) } }",
        "class C { private val m by lazy { 1 } }",
        "fun foo(x: Int) = x\nfun f() = listOf(foo(1, 2, 3)).size",
        "fun foo(x: Int) = x\nfun f() = listOf(foo(y = 1)).size",
    ] {
        let p = resolve(src);
        let failures: Vec<_> = p.diagnostics.iter().map(|(d, _)| (d.factory, d.args.clone())).collect();
        eprintln!("{src:?} -> {failures:?} {:?}", p.internal_errors);
    }
}

/// Resolves the file `$KTRS_DEBUG_FILE` alone (debugging aid).
#[test]
#[ignore]
fn debug_file() {
    let Some(path) = std::env::var_os("KTRS_DEBUG_FILE") else { return };
    let text = std::fs::read_to_string(path).expect("file");
    let p = resolve(&text);
    eprintln!("internal errors: {:?}", p.internal_errors);
    eprintln!("diagnostics: {:?}", reported(&p));
    // `DeclKey { body: Some(BodyId(b)), decl: DeclId(d) }` in a message: show the declaration.
    for (_, m) in &p.internal_errors {
        let (Some(b), Some(d)) = (m.find("BodyId("), m.find("DeclId(")) else { continue };
        let num = |i: usize, skip: usize| -> u32 { m[i + skip..].split(')').next().unwrap().parse().unwrap() };
        let file = p.phase.r.hir_file(ktrs_sema::hir::FileId::new(0));
        let src = file.body(ktrs_sema::hir::BodyId::new(num(b, 7))).decl(ktrs_sema::hir::DeclId::new(num(d, 7))).source.node;
        let n = p.trees[0].node(ktrs_syntax::NodeId(src.0));
        let t = p.trees[0].text();
        let line = t[..n.start as usize].matches('\n').count() + 1;
        eprintln!("DECL at line {line}: {}", &t[n.start as usize..(n.end as usize).min(n.start as usize + 120)]);
    }
}

#[test]
fn top_level_lambda_with_expected_type() {
    let p = resolve("val f: (s: String) -> Int = { it.length }\nval g: String.() -> Int = { this.length }\n");
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}

#[test]
fn java_members_of_mapped_classes() {
    if std::env::var_os("JAVA_HOME").is_none() {
        return;
    }
    let p = resolve("fun f(e: Throwable) = e.getLocalizedMessage()\nfun g(e: Throwable) = e.localizedMessage\nfun h(s: StringBuilder) = s.length\n");
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}

/// Factories and marked texts of the reported diagnostics.
fn reported(p: &ktrs_resolve::harness::ResolvedProject) -> Vec<(&'static str, String)> {
    let t = p.trees[0].text();
    p.diagnostics.iter().map(|(d, r)| (d.factory, r.map(|(s, e)| t[s as usize..e as usize].to_string()).unwrap_or_default())).collect()
}

#[test]
fn inapplicable_candidate_specific_diagnostics() {
    // A type parameter as an expression is reported by checkers (`ConeTypeParameterInQualifiedAccess`);
    // a wrong number of type arguments replaces the generic INAPPLICABLE_CANDIDATE.
    let p = resolve("fun <T> g(t: T) {}\nfun <T> f() { T.toString(); g<Int, Int>(1) }\n");
    assert_eq!(reported(&p), vec![("WRONG_NUMBER_OF_TYPE_ARGUMENTS", "<Int, Int>".to_string())]);
}

#[test]
fn synthetic_calls() {
    // `when`/`try`/`?:`/`!!` are calls of synthetic generic functions: their branches are inferred
    // together (and with the outer call when they are arguments).
    let p = resolve(
        "fun <T> id(x: T): T = x\nfun take(x: Long) {}\nfun takeList(x: List<String>) {}\n\
         fun test(b: Boolean, s: String?) {\n\
         val a: Long = if (b) 1 else 2\n\
         take(if (b) 1 else 2)\n\
         takeList(if (b) emptyList() else listOf(\"a\"))\n\
         val l: List<String> = when { b -> emptyList(); else -> listOf(\"a\") }\n\
         val m: String = s ?: \"\"\n\
         val k = s!!.length\n\
         val x: Int = try { 1 } catch (e: Exception) { 2 }\n\
         val r = if (b) id(1) else id(\"\")\n\
         val f = ::take\n\
         val g: (Long) -> Unit = ::take\n\
         val n = s ?: return\n\
         n.length\n\
         }\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", reported(&p));
    assert_eq!(types_of(&p, "if (b) 1 else 2"), vec!["kotlin.Long".to_string(); 2]);
    assert_eq!(types_of(&p, "::take"), vec!["kotlin.reflect.KFunction1<kotlin.Long, kotlin.Unit>".to_string(); 2]);
}

#[test]
fn explicit_type_arguments_of_inner_and_local_class_constructors() {
    // Constructors take only the class's own type parameters as explicit type arguments.
    let p = resolve("class O<E> { inner class I<F> }\nfun f(o: O<String>) = o.I<Int>()\nfun <T> g() { class L<S>; L<Int>() }\n");
    assert_eq!(reported(&p), vec![]);
}

#[test]
fn when_subject_smart_casts() {
    // The subject access of `when (x)` is a property access of the subject variable: `is` checks
    // smart cast the subject (and, through the alias, `x`), also inside arguments of generic calls.
    let p = resolve(
        "sealed interface D { class A(val t: String) : D; class B(val r: String) : D }\n\
         fun f(d: D): Map<String, Any?> = when (d) { is D.A -> mapOf(\"t\" to d.t); is D.B -> mapOf(\"r\" to d.r) }\n\
         fun g(d: Any) = when (val x = d) { is D.B -> x.r + d.r; else -> \"\" }\n\
         fun h(s: String?) = when (s) { null -> 0; else -> s.length }\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", reported(&p));
}

#[test]
fn unqualified_super_with_several_supertypes() {
    // `findTypesForSuperCandidates`: the supertype declaring the called member.
    let p = resolve("interface A { fun foo() {} }\ninterface B { fun bar() {} }\nclass C : A, B { override fun foo() { super.foo(); super.bar(); super.hashCode() } }\n");
    assert_eq!(reported(&p), vec![]);
}

#[test]
fn delegated_properties() {
    // Implicitly typed delegated variables get the type of `getValue`; `provideDelegate` is used
    // when it resolves.
    let p = resolve(
        "import kotlin.properties.Delegates\nimport kotlin.reflect.KProperty\n\
         class R<T>(val v: T) { operator fun getValue(t: Any?, p: KProperty<*>): T = v }\n\
         class P<T>(val v: T) { operator fun provideDelegate(t: Any?, p: KProperty<*>): R<T> = R(v) }\n\
         class C { val w by P(\"s\"); val a by lazy { 1 }; fun f() = w.length + a }\n\
         val top by P(1)\nfun h() = top + 1\n\
         fun g(m: Map<String, Any?>) {\n\
         val x by lazy { \"s\" }; x.length\n\
         var z by Delegates.notNull<Int>(); z = 1; z + 1\n\
         val w by P(\"s\"); w.length\n\
         val q: Int by m; q + 1\n\
         }\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", reported(&p));
}

#[test]
fn imported_java_enum_entries_of_unloaded_classes() {
    // Members of Java classes are built on demand, also for imports of their static members.
    if std::env::var_os("JAVA_HOME").is_none() {
        return;
    }
    let p = resolve("import java.lang.annotation.ElementType.ANNOTATION_TYPE\nimport java.util.concurrent.TimeUnit.SECONDS\nval x = ANNOTATION_TYPE\nval y = SECONDS\n");
    assert_eq!(reported(&p), vec![]);
}

#[test]
fn calls_on_unresolvable_receivers_are_not_reported() {
    // `ErrorNodeDiagnosticCollectorComponent.cannotBeResolved`: unresolved receivers and an
    // ambiguous `super` suppress the errors of the calls on them.
    let p = resolve("fun f() { foo.bar(); unknown().x }
interface I { fun m() {} }
interface J { fun m() {} }
class C : I, J { override fun m() { super.m() } }
");
    assert_eq!(reported(&p), vec![("UNRESOLVED_REFERENCE", "foo".to_string()), ("UNRESOLVED_REFERENCE", "unknown".to_string()), ("AMBIGUOUS_SUPER", "super".to_string())]);
}

#[test]
fn backing_field_of_property_with_inferred_type() {
    let p = resolve("class C {\n    val zz = 1\n        get() = field * 2\n    var s = \"\"\n        set(v) { field = v + field.length }\n}\n");
    assert_eq!(reported(&p), vec![]);
}

#[test]
fn calls_on_this_before_the_super_call_are_not_reported() {
    let p = resolve("open class Base(p: Any?) { fun foo(): Int = 1 }\nclass B : Base {\n    constructor() : super(this.foo())\n}\n");
    assert_eq!(reported(&p), vec![("INSTANCE_ACCESS_BEFORE_SUPER_CALL", "this".to_string())]);
}

#[test]
fn super_constructor_call_to_an_interface() {
    let p = resolve("interface I\nabstract class A : I()\n");
    assert_eq!(reported(&p), vec![("NO_CONSTRUCTOR", "()".to_string())]);
}

#[test]
fn imported_inherited_members_of_objects() {
    let p = resolve("package a\nimport a.K.f\nimport a.K.p\nopen class Base { fun f() {}\n val p = 1 }\nobject K : Base()\nfun t() { f(); p }\n");
    assert_eq!(reported(&p), vec![]);
}

#[test]
fn outer_class_receiver_of_nested_class() {
    let p = resolve("class Outer {\n    fun function() = 42\n    inner class Inner\n    class Nested {\n        fun f() = function()\n        fun g() = Inner()\n    }\n}\n");
    assert_eq!(reported(&p), vec![("INACCESSIBLE_OUTER_CLASS_RECEIVER", "function".to_string()), ("INACCESSIBLE_OUTER_CLASS_RECEIVER", "Inner".to_string())]);
}

#[test]
fn local_variable_without_type_and_initializer() {
    let p = resolve("fun f() {\n    val x\n}\n");
    assert_eq!(reported(&p), vec![("VARIABLE_WITH_NO_TYPE_NO_INITIALIZER", "x".to_string())]);
}
