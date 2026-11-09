//! Self-written regressions for unresolved callable references: the unresolved name is reported
//! for references outside and inside calls, and only the left-hand side when it is unresolved
//! itself (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;

#[test]
fn unresolved_callable_references_are_reported() {
    let source = r#"class Holder
fun take(a: Any) {}
fun use() {
    val first = ::missing
    Holder::absent
    take(::gone)
    Unknown::toString
    val fine = Holder::toString
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let mut found: Vec<(String, String)> = project
        .diagnostics
        .iter()
        .map(|(d, _)| {
            let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
            (d.factory.to_string(), source[start as usize..end as usize].to_string())
        })
        .collect();
    found.sort();
    let expected: Vec<(String, String)> = ["absent", "gone", "missing", "Unknown"].iter().map(|n| ("UNRESOLVED_REFERENCE".to_string(), n.to_string())).collect();
    let mut expected = expected;
    expected.sort();
    assert_eq!(found, expected);
}
