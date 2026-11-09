//! Self-written regressions for classes of the root package used without import from another
//! package (`resolveRootPartOfQualifier`, KT-72173): they resolve as receivers of a qualified
//! access (`Root.Nested()`, `Obj.h()`), not as values or calls (expectations confirmed with
//! kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn root_package_classes_resolve_only_as_receivers() {
    let root = r#"class Root {
    class Nested { fun f() = 1 }
    companion object { fun g() = 2 }
}
object Obj { fun h() = 3 }
"#;
    let source = r#"package pkg

fun use() {
    Root.Nested().f()
    Root.g()
    Obj.h()
    val a = Obj
    val b = Root()
    val c: Root.Nested? = null
}
"#;
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("root.kt".into(), root.into()), ("use.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let files = [FileId::new(0), FileId::new(1)];
    let mut errors: Vec<(usize, usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &files, &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let file = d.file.idx();
            let text = if file == 0 { root } else { source };
            let (start, _) = d.range(&project.trees[file]).expect("diagnostic position");
            let line_start = text[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (file, text[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory.to_string())
        })
        .collect();
    errors.sort();
    let e = |l: usize, c: usize| (1, l, c, "UNRESOLVED_REFERENCE".to_string());
    assert_eq!(errors, vec![e(7, 13), e(8, 13)]);
}
