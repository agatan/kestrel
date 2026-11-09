//! Self-written regressions for WRONG_ANNOTATION_TARGET on annotations of types
//! (`FirTypeAnnotationChecker`), expressions (`FirExpressionAnnotationChecker`) and local
//! declarations, including type parameters of local classes (expectations confirmed with kotlinc
//! 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (line, message) of every WRONG_ANNOTATION_TARGET.
fn wrong_targets(source: &str) -> Vec<(usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut out: Vec<(usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.factory == "WRONG_ANNOTATION_TARGET")
        .map(|d| {
            let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
            assert_eq!(&source[start as usize..end as usize], "@empty");
            (source[..start as usize].matches('\n').count() + 1, messages::render(d.factory, &d.args).expect("message"))
        })
        .collect();
    out.sort();
    out
}

fn message(target: &str) -> String {
    format!("This annotation is not applicable to target '{target}'. Applicable targets: ")
}

#[test]
fn annotations_of_local_declarations_and_expressions_are_checked() {
    let source = r#"@Target() annotation class empty
fun foo(y: Int): Int {
    @empty fun bar(@empty z: Int) = z + 1
    @empty val local = bar(y)
    class L<@empty T>
    return local
}
val z = @empty 0
"#;
    assert_eq!(
        wrong_targets(source),
        vec![(3, message("local function")), (3, message("value parameter")), (4, message("local variable")), (5, message("type parameter")), (8, message("expression"))]
    );
}

#[test]
fn type_annotations_are_checked() {
    let source = r#"@Target() annotation class empty
@Target(AnnotationTarget.TYPE) annotation class TypeOnly
fun foo(y: @empty Int, w: @TypeOnly Int): @empty Int {
    val q: @empty Int = 1
    val l: List<@empty String> = listOf()
    return q
}
"#;
    let usage = message("type usage");
    assert_eq!(wrong_targets(source), vec![(3, usage.clone()), (3, usage.clone()), (4, usage.clone()), (5, usage)]);
}
