//! Self-written regressions for calls of overrides of JDK members that Kotlin hides in their
//! declaring class (`List.getFirst`/`getLast` of JDK 21, KT-65440): such calls stay visible and
//! are reported as DEPRECATION (FIR `CallToDeprecatedOverrideOfHidden`).
//!
//! Requires a JDK 21+ runtime image (`JAVA_HOME`), where `java.util.List` declares `getFirst`.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (factory, token, message) of every reported diagnostic.
fn check(source: &str) -> Vec<(String, String, String)> {
    let classpath = vec![stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")];
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &classpath,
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
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        let message = messages::render(d.factory, &d.args).expect("diagnostic message");
        (d.factory.into(), source[start as usize..end as usize].into(), message)
    })
    .collect()
}

#[test]
fn calls_of_overrides_of_hidden_list_members_are_deprecated() {
    let source = r#"
fun calls(items: ArrayList<String>, linked: java.util.LinkedList<String>, list: List<String>) {
    items.getFirst()
    items.getLast()
    linked.getFirst()
    items.first()
    list.first()
    items.removeFirst()
}

class Items<T> : ArrayList<T>() {
    override fun getFirst(): T = super.getFirst()
}

@Suppress("DEPRECATION")
fun suppressed(items: ArrayList<String>) = items.getFirst()
"#;
    let findings = check(source);
    let deprecations: Vec<_> = findings.iter().filter(|d| d.0 == "DEPRECATION").map(|d| d.1.as_str()).collect();
    assert_eq!(deprecations, ["getFirst", "getLast", "getFirst", "getFirst"], "{findings:?}");
    let first = findings.iter().find(|d| d.0 == "DEPRECATION").expect("deprecation");
    assert_eq!(
        first.2,
        "'fun getFirst(): String!' is deprecated. This declaration will be renamed in a future version of Kotlin. Please consider using the 'first()' stdlib extension if the collection supports fast random access."
    );
    let last = findings.iter().filter(|d| d.0 == "DEPRECATION").nth(1).expect("deprecation");
    assert!(last.2.contains("'last()' stdlib extension"), "{last:?}");
    assert!(findings.iter().all(|d| d.0 != "UNRESOLVED_REFERENCE"), "{findings:?}");
}

#[test]
fn synthetic_properties_of_overrides_of_hidden_list_members_are_deprecated() {
    let source = r#"
fun properties(items: ArrayList<String>) {
    items.first
    items.last
}
"#;
    let findings = check(source);
    let deprecations: Vec<_> = findings.iter().filter(|d| d.0 == "DEPRECATION").map(|d| d.1.as_str()).collect();
    assert_eq!(deprecations, ["first", "last"], "{findings:?}");
}
