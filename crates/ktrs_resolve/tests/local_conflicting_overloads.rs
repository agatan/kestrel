//! Self-written regressions for CONFLICTING_OVERLOADS of local functions and constructors of local
//! classes declared in the same block (`FirConflictsExpressionChecker`). Hidden deprecations do not
//! apply to local declarations (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (line, column) of every CONFLICTING_OVERLOADS, 1-based.
fn conflicts(source: &str) -> Vec<(usize, usize)> {
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut out: Vec<(usize, usize)> = check_files(
        project.phase,
        &|f| &project.trees[f.idx()],
        &[FileId::new(0)],
        &|_| &settings,
        project.diagnostics.into_iter().map(|(d, _)| d).collect(),
    )
    .into_iter()
    .filter(|d| d.factory == "CONFLICTING_OVERLOADS")
    .map(|d| {
        let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
        let before = &source[..start as usize];
        let line = before.matches('\n').count() + 1;
        let column = start as usize - before.rfind('\n').map_or(0, |i| i + 1) + 1;
        (line, column)
    })
    .collect();
    out.sort();
    out
}

#[test]
fn local_functions_of_one_block_conflict() {
    let source = r#"fun outer() {
    fun same() {}
    fun same() {}
    fun Any.ext() {}
    fun ext(x: Any) = x
    class Local(val x: Int) {
        constructor() : this(0)
    }
    fun Local() {}
    @Deprecated("hidden", level = DeprecationLevel.HIDDEN)
    fun hidden(): Int = 0
    fun hidden(): String = ""
    run {
        fun same() {}
    }
}
"#;
    assert_eq!(conflicts(source), vec![(2, 5), (3, 5), (7, 9), (9, 5), (11, 5), (12, 5)]);
}
