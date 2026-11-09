//! Self-written regressions for the visibility checks of intersection overrides
//! (`FirOverrideChecker` over `processAllFunctions` / `processAllProperties` of the class scope):
//! a protected member of a superclass implementing a public interface member is reported on the
//! class (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (factory, token) of every access privilege diagnostic.
fn privileges(source: &str) -> Vec<(&'static str, String)> {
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
    .filter(|d| d.factory.contains("ACCESS_PRIVILEGE"))
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        (d.factory, source[start as usize..end as usize].to_string())
    })
    .collect()
}

#[test]
fn intersection_overrides_keep_the_interface_visibility() {
    let source = r#"interface Service {
    fun handle()
}
open class Base {
    protected fun handle() {}
}
class Impl : Base(), Service
val anonymous: Service = object : Base(), Service {}
open class Open {
    open fun handle() {}
}
class Fine : Open(), Service
"#;
    assert_eq!(privileges(source), vec![("CANNOT_WEAKEN_ACCESS_PRIVILEGE", "Impl".to_string()), ("CANNOT_WEAKEN_ACCESS_PRIVILEGE", "object".to_string())]);
}

#[test]
fn intersection_override_setters() {
    let source = r#"open class Holder {
    var value: Int = 0
        protected set
}
interface Value {
    var value: Int
}
abstract class Both : Holder(), Value
"#;
    // An accessor visibility differing from the property's is a warning (`wouldMissDiagnosticInK1`).
    assert_eq!(privileges(source), vec![("CANNOT_WEAKEN_ACCESS_PRIVILEGE_WARNING", "Both".to_string())]);
}
