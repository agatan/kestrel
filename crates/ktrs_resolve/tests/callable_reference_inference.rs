//! Self-written regressions for CANNOT_INFER_PARAMETER_TYPE on callable references whose type
//! arguments stay uninferred (`FirCallableReferenceAccess` is a qualified access with implicit
//! type arguments), also inside `if` (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn uninferred_callable_reference_type_arguments() {
    let source = r#"fun <K> bar4(): K = null as K
fun <K> foo4(): K = null as K
fun bar2(): Int = 1
fun <T> id(x: T): T = x
fun use(flag: Boolean) {
    val inv = if (flag) { ::bar4 } else { ::foo4 }
    val ok = if (flag) { ::bar2 } else { ::foo4 }
    val single = ::foo4
    val typed: () -> String = ::foo4
    val passed = id(::bar2)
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
    let e = |l: usize, c: usize| (l, c, "CANNOT_INFER_PARAMETER_TYPE".to_string());
    assert_eq!(errors, vec![e(6, 29), e(6, 45), e(8, 20)]);
}
