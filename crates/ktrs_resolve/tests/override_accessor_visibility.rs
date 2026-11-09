//! Self-written regressions for override visibility checks delegated to property accessors
//! (`FirOverrideChecker.checkVisibility`): a `private set` on an override of a `var` whose setter
//! is visible weakens the setter.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (factory, token) of every reported diagnostic with the given factories.
fn check(source: &str, factories: &[&str]) -> Vec<(String, String)> {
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
    check_files(
        project.phase,
        &|f| &project.trees[f.idx()],
        &[FileId::new(0)],
        &|_| &settings,
        project.diagnostics.into_iter().map(|(d, _)| d).collect(),
    )
    .into_iter()
    .filter(|d| factories.contains(&d.factory))
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        (d.factory.into(), source[start as usize..end as usize].into())
    })
    .collect()
}

#[test]
fn weakened_setters_of_overrides_are_reported_on_their_modifier() {
    let source = r#"
interface Counter {
    val read: Int
    var write: Int
}

abstract class Base {
    abstract var count: Int
    protected abstract var guarded: Int
}

class Impl : Base(), Counter {
    override var read: Int = 0
        private set
    override var write: Int = 0
        private set
    override var count: Int = 0
        internal set
    override var guarded: Int = 0
        private set
}
"#;
    let findings = check(source, &["CANNOT_WEAKEN_ACCESS_PRIVILEGE", "CANNOT_CHANGE_ACCESS_PRIVILEGE"]);
    assert_eq!(
        findings,
        [
            ("CANNOT_WEAKEN_ACCESS_PRIVILEGE".to_string(), "private".to_string()),
            ("CANNOT_WEAKEN_ACCESS_PRIVILEGE".to_string(), "internal".to_string()),
            ("CANNOT_WEAKEN_ACCESS_PRIVILEGE".to_string(), "private".to_string()),
        ],
        "{findings:?}"
    );
}

#[test]
fn weakened_properties_and_functions_are_still_reported() {
    let source = r#"
open class Base {
    open val shown: Int = 0
    open fun run() {}
}

class Impl : Base() {
    internal override val shown: Int = 1
    protected override fun run() {}
}
"#;
    let findings = check(source, &["CANNOT_WEAKEN_ACCESS_PRIVILEGE"]);
    assert_eq!(findings.iter().map(|d| d.1.as_str()).collect::<Vec<_>>(), ["internal", "protected"], "{findings:?}");
}
