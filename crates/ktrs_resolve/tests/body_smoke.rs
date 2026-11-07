//! Smoke tests of body resolution over in-memory sources (with kotlin-stdlib when available).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::{ExprKind, Src};

fn resolve(src: &str) -> ktrs_resolve::harness::ResolvedProject {
    let cp: Vec<_> = stdlib_jar().into_iter().collect();
    let m = MemoryModule { name: "m".into(), files: vec![("a.kt".into(), src.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings { language_version: ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 3 }, ..Default::default() } };
    build(&[m], &cp).resolve_all()
}

/// Types of all expressions whose source text equals `text`.
fn types_of(p: &ktrs_resolve::harness::ResolvedProject, text: &str) -> Vec<String> {
    let tree = &p.trees[0];
    let model = ktrs_resolve::body::model::FileModel::new(p.phase, ktrs_sema::hir::FileId(0));
    let mut out = Vec::new();
    for (i, n) in tree.nodes().iter().enumerate() {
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
    for b in p.phase.file_results(ktrs_sema::hir::FileId(0)) {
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
    for b in p.phase.file_results(ktrs_sema::hir::FileId(0)) {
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
    ] {
        let p = resolve(src);
        let failures: Vec<_> = p.diagnostics.iter().map(|(d, _)| (d.factory, d.args.clone())).collect();
        eprintln!("{src:?} -> {failures:?} {:?}", p.internal_errors);
    }
}
