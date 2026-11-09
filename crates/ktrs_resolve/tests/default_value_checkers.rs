//! Self-written regressions for checking resolved parameter default expressions.
use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn checked(source: &str) -> Vec<(String, u32, String)> {
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[
            stdlib_jar().expect("kotlin-stdlib required"),
            jdk_image().expect("JDK required"),
        ],
    )
    .resolve_all();
    assert!(
        project.internal_errors.is_empty(),
        "{:?}",
        project.internal_errors
    );
    let settings = DiagnosticSettings {
        compiler_version: Some((2, 4, 21)),
        ..Default::default()
    };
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
        (
            d.factory.into(),
            start,
            source[start as usize..end as usize].into(),
        )
    })
    .collect()
}

#[test]
fn parameter_defaults_are_checked_for_all_function_body_forms() {
    let source = r#"
class R { @Deprecated("x") fun old(a: Int): Int = a }
fun block(r: R = R().also { it.old(1) }) {}
fun inferred(r: Int = R().old(2)) = r
fun inferredNested(r: R = R().also { it.old(8) }) = r
fun explicit(r: Int = R().old(3)): Int = r
class Primary(val r: Int = R().old(4))
class Secondary { constructor(r: Int = R().old(5)) }
fun local() {
    fun nested(r: Int = R().old(6)) = r
    nested()
}
@Suppress("DEPRECATION") fun suppressed(r: Int = R().old(7)) = r
"#;
    let expected = source
        .match_indices("old(")
        .skip(1) // The declaration is not a deprecated use.
        .take(7) // The final use is suppressed.
        .map(|(start, _)| ("DEPRECATION".into(), start as u32, "old".into()))
        .collect::<Vec<_>>();
    assert_eq!(checked(source), expected);
}

#[test]
fn parameter_defaults_run_other_expression_checkers() {
    let source = "fun inferred(value: Int = 1!!) = value\n";
    assert_eq!(
        checked(source),
        vec![(
            "UNNECESSARY_NOT_NULL_ASSERTION".into(),
            source.find("!!").expect("assertion position") as u32,
            "!!".into(),
        )]
    );
}
