//! Self-written expression usage regressions, confirmed with kotlinc 2.4.21.
use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn check(source: &str) -> Vec<(String, usize, String)> {
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("stdlib"), jdk_image().expect("JDK")],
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
        let (s, e) = d.range(&project.trees[0]).expect("position");
        (
            d.factory.into(),
            s as usize,
            source[s as usize..e as usize].into(),
        )
    })
    .collect()
}

#[test]
fn completed_generic_unit_lambda_discards_last_expression() {
    let source = r#"
class Scope<T>
class Stub<T> { infix fun answers(answer: Scope<T>.(Int) -> T) {} }
fun <T> every(block: () -> T): Stub<T> = Stub()
fun run() {}
fun sample(values: MutableList<Int>) {
    every { run() } answers { values.add(2); Unit }
    every { values.add(1); Unit } answers { values.add(2); Unit }
    every { 1 } answers { 2 }
}
"#;
    let expected = source
        .match_indices("Unit }")
        .filter(|(s, _)| source[..*s].ends_with("values.add(2); "))
        .map(|(s, _)| ("UNUSED_EXPRESSION".into(), s, "Unit".into()))
        .collect::<Vec<_>>();
    assert_eq!(check(source), expected);
}

#[test]
fn usage_and_side_effects_follow_fir() {
    let source = r#"
fun consume(block: () -> Unit) {}
fun value(block: () -> Int) = block()
fun effect() {}
fun sample(p: Int) {
    consume { Unit }
    value { 42 }
    val local = 1
    local
    p
    7
    effect();
    { effect() }
    @Suppress("UNUSED_EXPRESSION") val suppressed = consume { Unit }
}
"#;
    let expected = [
        ("UNUSED_EXPRESSION", "Unit", source.find("Unit }").unwrap()),
        (
            "UNUSED_EXPRESSION",
            "local",
            source.find("local\n").unwrap(),
        ),
        ("UNUSED_EXPRESSION", "p", source.find("p\n").unwrap()),
        ("UNUSED_EXPRESSION", "7", source.find("7\n").unwrap()),
        (
            "UNUSED_LAMBDA_EXPRESSION",
            "{ effect() }",
            source.find("{ effect() }").unwrap(),
        ),
    ]
    .into_iter()
    .map(|(f, t, s)| (f.into(), s, t.into()))
    .collect::<Vec<_>>();
    assert_eq!(check(source), expected);
}
