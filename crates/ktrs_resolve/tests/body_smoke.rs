//! Smoke tests of body resolution over in-memory sources (with kotlin-stdlib when available).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::{ExprKind, Src};

fn resolve(src: &str) -> ktrs_resolve::harness::ResolvedProject {
    let cp: Vec<_> = stdlib_jar().into_iter().collect();
    let m = MemoryModule { name: "m".into(), files: vec![("a.kt".into(), src.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() };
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
