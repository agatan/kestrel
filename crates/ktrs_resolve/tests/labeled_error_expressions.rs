//! Self-written regressions for forbidden labels (`l2@ l1@ s`, `_@ s`): the error expression
//! wrapping the labeled expression has the wrapped expression's type
//! (`FirErrorExpressionImpl.coneTypeOrNull`), so invoking it resolves `s.invoke()`; the
//! diagnostics of error expressions are reported on the label (not for desugared `for` loops)
//! and for literals (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn forbidden_labels_keep_the_labeled_expression_type_and_are_reported() {
    let source = r#"fun bar(s: () -> Int) {
    val a: Int = (l2@ l1@ s)()
    val b: Int = (_@ s).invoke()
    val c: String = (__@ _@ s)().toString()
    val d: Int = (l2@ l1@ s)().plus(1)
}
fun loops(s: String) {
    a@ b@ for (i in 1..2) { }
    c@ d@ while (true) { break }
    e@ g@ do { } while (false)
    _@ for (i in 1..2) { }
    __@ while (true) { break }
    val l = m@ n@ { 1 }
    val i = 0x
    val c = ''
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
    let multiple = "MULTIPLE_LABELS_ARE_FORBIDDEN";
    let underscore = "UNDERSCORE_IS_RESERVED";
    assert_eq!(
        errors,
        vec![
            e(2, 19, multiple),
            e(3, 19, underscore),
            e(4, 22, underscore),
            e(4, 26, underscore),
            e(5, 19, multiple),
            e(9, 5, multiple),
            e(10, 5, multiple),
            e(12, 5, underscore),
            e(13, 13, multiple),
            e(14, 13, "INT_LITERAL_OUT_OF_RANGE"),
            e(15, 13, "EMPTY_CHARACTER_LITERAL"),
        ]
    );
}
