//! Self-written regressions for bare types on the right of `as`/`is` (`withTypeArgumentsForBareType`):
//! an inner class of a generic class without its outer arguments, inferable neither from `Any` nor
//! captured from a function, is NO_TYPE_ARGUMENTS_ON_RHS (it was not reported, and a
//! CAST_NEVER_SUCCEEDS / USELESS_CAST warning was). kotlinc 2.4.21 positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `a.kt` (the first file) as (line, column, message).
fn errors(files: &[(&str, &str)]) -> Vec<(usize, usize, String)> {
    let source = files[0].1;
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect(),
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    errors
}

#[test]
fn bare_type_arguments() {
    let source = r#"package pk.sub

class TOuter<F> {
    inner class Inner
}

fun foo(y: Any) {
    class Outer<F> {
        inner class Inner
    }
    y as Outer<*>.Inner
    y as Outer.Inner
    y as TOuter.Inner
}
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![
        (12, 10, "One type argument expected. Use 'Outer<*>.Inner' if you do not intend to pass type arguments.".into()),
        (13, 10, "One type argument expected. Use 'TOuter<*>.Inner' if you do not intend to pass type arguments.".into()),
    ]);
}
