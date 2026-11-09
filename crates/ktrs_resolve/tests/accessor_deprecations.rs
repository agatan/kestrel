//! Self-written regressions for deprecations of Kotlin property accessors
//! (`getDeprecationsAnnotationInfoByUseSiteFromAccessors`): `@Deprecated get` / `@get:Deprecated`
//! apply to reads, `@Deprecated set` / `@set:Deprecated` to assignments.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (token, message) of every DEPRECATION.
fn deprecations(source: &str) -> Vec<(String, String)> {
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
    .filter(|d| d.factory == "DEPRECATION")
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        (source[start as usize..end as usize].into(), messages::render(d.factory, &d.args).expect("diagnostic message"))
    })
    .collect()
}

#[test]
fn accessor_deprecations_apply_to_their_use_sites() {
    let source = r#"
class Settings {
    var readOld: String = ""
        @Deprecated("use readNew") get
    var writeOld: String = ""
        @Deprecated("use writeNew") set
    @get:Deprecated("targeted getter")
    val targeted: Int = 0
    @Deprecated("whole")
    var whole: Int = 0
    val plain: Int = 0
}

fun use(s: Settings) {
    s.readOld
    s.readOld = "a"
    s.writeOld
    s.writeOld = "b"
    s.targeted
    s.whole
    s.whole = 1
    s.plain
}

fun Settings.ext() {
    readOld
}
"#;
    let found = deprecations(source);
    let tokens: Vec<&str> = found.iter().map(|d| d.0.as_str()).collect();
    assert_eq!(tokens, ["readOld", "writeOld", "targeted", "whole", "whole", "readOld"], "{found:?}");
    // kotlinc 2.4.21 renders the property (`FirDiagnosticRenderers.SYMBOL`).
    assert_eq!(found[0].1, "'var readOld: String' is deprecated. use readNew.");
    assert_eq!(found[1].1, "'var writeOld: String' is deprecated. use writeNew.");
    assert_eq!(found[2].1, "'val targeted: Int' is deprecated. targeted getter.");
}
