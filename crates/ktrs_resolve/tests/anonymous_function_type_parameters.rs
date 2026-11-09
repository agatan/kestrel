//! Self-written regressions for type parameters of anonymous functions (`fun <T> (t: T) {}`):
//! forbidden (TYPE_PARAMETERS_NOT_ALLOWED), but in scope for the function's types
//! (`withTypeParametersOf(anonymousFunction)`), so `T` is not unresolved (expectations confirmed
//! with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn anonymous_function_type_parameters_are_in_scope() {
    let source = r#"interface A
fun devNull(a: Any?) {}
val generic = fun <T> (t: T): T = t
fun outer() {
    devNull(fun <T> T.() {})
    devNull(fun <T> (t: T) where T : A {})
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
    let e = |l: usize, c: usize, f: &str| (l, c, f.to_string());
    assert_eq!(errors, vec![e(3, 19, "TYPE_PARAMETERS_NOT_ALLOWED"), e(5, 17, "TYPE_PARAMETERS_NOT_ALLOWED"), e(6, 17, "TYPE_PARAMETERS_NOT_ALLOWED")]);
}
