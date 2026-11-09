//! Self-written regressions for UPPER_BOUND_VIOLATED on explicit type arguments of calls and
//! constructor calls (`FirUpperBoundViolatedQualifiedAccessExpressionChecker`; not the
//! TYPE_MISMATCH of the constraint error) and on type arguments inside function types
//! (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn explicit_type_arguments_and_function_type_parts_are_checked() {
    let source = r#"open class Base
open class Box<T : Base>
class Holder<F : (Box<Char>) -> Box<Base>> {
    val made = Box<String>()
    val f: (Box<Int>) -> Box<Base>? = { null }
}
fun <T : Any> needsAny() {}
fun <T : Number> needsNumber() {}
fun use() {
    needsAny<String?>()
    needsAny<String>()
    needsNumber<Int>()
    needsNumber<String>()
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, String, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
            (source[..start as usize].matches('\n').count() + 1, d.factory.to_string(), source[start as usize..end as usize].to_string())
        })
        .collect();
    errors.sort();
    let expected: Vec<(usize, String, String)> = [(3, "Char"), (4, "String"), (5, "Int"), (10, "String?"), (13, "String")]
        .iter()
        .map(|(l, t)| (*l, "UPPER_BOUND_VIOLATED".to_string(), t.to_string()))
        .collect();
    assert_eq!(errors, expected);
}
