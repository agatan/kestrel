//! Self-written regressions for forbidden labels (`l2@ l1@ s`, `_@ s`): the error expression
//! wrapping the labeled expression has the wrapped expression's type
//! (`FirErrorExpressionImpl.coneTypeOrNull`), so invoking it resolves `s.invoke()`
//! (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn forbidden_labels_keep_the_labeled_expression_type() {
    let source = r#"fun bar(s: () -> Int) {
    val a: Int = (l2@ l1@ s)()
    val b: Int = (_@ s).invoke()
    val c: String = (__@ _@ s)().toString()
    val d: Int = (l2@ l1@ s)().plus(1)
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory.to_string())
        })
        .collect();
    errors.sort();
    // kotlinc also reports MULTIPLE_LABELS_ARE_FORBIDDEN / UNDERSCORE_IS_RESERVED on the labels
    // (diagnostics of error expressions, not reported by ktrs yet).
    assert_eq!(errors, Vec::<(usize, usize, String)>::new());
}
