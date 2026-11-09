//! Self-written regressions for checks of annotation types (`annotationTypeRef` visited by the
//! type ref checkers): OPT_IN_USAGE and DEPRECATION on annotation usages of declarations,
//! parameters and local declarations (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn annotation_types_need_opt_in_and_report_deprecation() {
    let source = r#"@RequiresOptIn(level = RequiresOptIn.Level.WARNING)
annotation class Exp

@Exp
annotation class EAnno

@Deprecated("old")
annotation class Old(val s: String = "")

@EAnno fun function() {}
fun parameter(@EAnno p: String) {}
@Old class C
@Old("x") fun g() {}
fun insideBody() {
    @EAnno fun local() {}
    @Old val v = 1
}
@OptIn(Exp::class)
@EAnno fun accepted() {}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut found: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.factory == "OPT_IN_USAGE" || d.factory == "DEPRECATION")
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory.to_string())
        })
        .collect();
    found.sort();
    let e = |l: usize, c: usize, f: &str| (l, c, f.to_string());
    assert_eq!(
        found,
        vec![
            e(10, 2, "OPT_IN_USAGE"),
            e(11, 16, "OPT_IN_USAGE"),
            e(12, 2, "DEPRECATION"),
            e(13, 2, "DEPRECATION"),
            e(15, 6, "OPT_IN_USAGE"),
            e(16, 6, "DEPRECATION"),
        ]
    );
}
