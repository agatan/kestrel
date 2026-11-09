//! Self-written regressions for members found only through an unstable smart cast
//! (`FirUnstableSmartcastTypeScope`): kotlinc reports SMARTCAST_IMPOSSIBLE on the receiver, not
//! UNRESOLVED_REFERENCE on the member.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (factory, token, message) of every reported diagnostic.
fn check(source: &str) -> Vec<(String, String, String)> {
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
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        let message = messages::render(d.factory, &d.args).expect("diagnostic message");
        (d.factory.into(), source[start as usize..end as usize].into(), message)
    })
    .collect()
}

fn errors(findings: &[(String, String, String)]) -> Vec<(&str, &str)> {
    findings.iter().filter(|d| d.0 != "UNUSED_EXPRESSION").map(|d| (d.0.as_str(), d.1.as_str())).collect()
}

#[test]
fn mutable_property_smart_cast_members_are_impossible_not_unresolved() {
    let source = r#"
class Holder(var value: Any?)

fun member(h: Holder): Int {
    if (h.value is String) {
        h.value.hashCode()
        return h.value.length
    }
    return 0
}

fun stableCopy(h: Holder): Int {
    val v = h.value
    return if (v is String) v.length else 0
}
"#;
    let findings = check(source);
    assert_eq!(errors(&findings), [("SMARTCAST_IMPOSSIBLE", "h.value")], "{findings:?}");
    assert_eq!(
        findings[0].2,
        "Smart cast to 'String' is impossible, because 'value' is a mutable property that could be mutated concurrently."
    );
}

#[test]
fn captured_variable_smart_cast_members_are_impossible_not_unresolved() {
    let source = r#"
fun later(block: () -> Unit) = block

fun assignedInLambda(input: Any?): Int {
    var x: Any? = input
    if (x is String) {
        later { x = 1 }
        return x.length
    }
    return 0
}

fun readInLambda(input: Any?) {
    var x: Any? = input
    if (x is String) {
        later { x.length }
        x = 1
    }
}

fun reassignedWithOtherType(input: Any?) {
    var x: Any? = input
    if (x is String) {
        later {
            x.length
            x = 1
        }
    }
}

fun notCaptured(input: Any?): Int {
    var x: Any? = input
    if (x is String) return x.length
    return 0
}
"#;
    let findings = check(source);
    // A revisited lambda that reassigns `x` clears the smart cast: no member is found at all.
    assert_eq!(
        errors(&findings),
        [("SMARTCAST_IMPOSSIBLE", "x"), ("SMARTCAST_IMPOSSIBLE", "x"), ("UNRESOLVED_REFERENCE", "length")],
        "{findings:?}"
    );
    assert!(findings[0].2.contains("local variable that is mutated in a capturing closure"), "{findings:?}");
}
