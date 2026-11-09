//! Self-written regressions for type mismatches of call arguments and lambda results
//! (`argumentTypeMismatch` / `mapConstraintSystemError`): ARGUMENT_TYPE_MISMATCH on the
//! argument, RETURN_TYPE_MISMATCH on a lambda's result with the expected type first
//! (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn mismatches_are_reported_on_arguments_and_lambda_results() {
    let source = r#"fun <T : Number> f(t: T) {}
fun <T> g(a: T, b: MutableList<T>) {}
fun <T : Comparable<T>> h(a: T, b: T) {}
fun <T> lam(f: () -> T, g: (T) -> Unit) {}
fun use(ml: MutableList<String>) {
    f("")
    g(1, ml)
    h(1, "")
    lam({ 1 }, { s: String -> })
    listOf(1).map<Int, String> { it }
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect());
    let mut errors: Vec<(usize, usize, String, String)> = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            let line = source[..start as usize].matches('\n').count() + 1;
            (line, start as usize - line_start + 1, d.factory.to_string(), d.args.first().cloned().unwrap_or_default())
        })
        .collect();
    errors.sort();
    let e = |l: usize, c: usize, f: &str| (l, c, f.to_string());
    assert_eq!(
        errors.iter().map(|(l, c, f, _)| (*l, *c, f.clone())).collect::<Vec<_>>(),
        vec![
            e(6, 5, "CANNOT_INFER_PARAMETER_TYPE"),
            e(6, 7, "ARGUMENT_TYPE_MISMATCH"),
            e(7, 10, "ARGUMENT_TYPE_MISMATCH"),
            e(8, 10, "ARGUMENT_TYPE_MISMATCH"),
            e(9, 11, "RETURN_TYPE_MISMATCH"),
            e(10, 34, "RETURN_TYPE_MISMATCH"),
        ]
    );
    // "Return type mismatch: expected 'String', actual 'Int'."
    assert_eq!(errors.last().map(|x| x.3.as_str()), Some("kotlin.String"));
}
