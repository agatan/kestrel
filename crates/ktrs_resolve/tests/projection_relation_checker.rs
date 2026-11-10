//! Self-written regressions for FirProjectionRelationChecker: CONFLICTING_PROJECTION,
//! CONFLICTING_PROJECTION_IN_TYPEALIAS_EXPANSION and REDUNDANT_PROJECTION, also through type
//! alias expansions (positions and messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn conflicting_projections() {
    let source = r#"class In<in T>
class Out<out T>
class Inv<T>
typealias TOut<T> = Out<T>
typealias TInv<T> = Inv<T>
typealias Nested<T> = Inv<Out<T>>

fun f1(a: In<in String>, b: Out<out String>, c: In<out String>, d: Out<in String>) {}
fun f2(a: TOut<in String>, b: TInv<in String>, c: Nested<in String>, d: TOut<out String>) {}
fun f3(a: Inv<In<out Int>>, b: (In<in Int>) -> Unit) {}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        // kotlinc prints no warnings when there are errors.
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    assert_eq!(
        errors,
        [
            (8, 52, "Projection conflicts with variance of the corresponding type parameter of 'In<out String>'. Remove the projection or replace it with '*'.".to_string()),
            (8, 72, "Projection conflicts with variance of the corresponding type parameter of 'Out<in String>'. Remove the projection or replace it with '*'.".to_string()),
            (9, 16, "Conflicting projection in type alias expansion in intermediate type 'Out<in String>'.".to_string()),
            (9, 58, "Conflicting projection in type alias expansion in intermediate type 'Inv<Out<in String>>'.".to_string()),
            (10, 18, "Projection conflicts with variance of the corresponding type parameter of 'In<out Int>'. Remove the projection or replace it with '*'.".to_string()),
        ]
    );
}

#[test]
fn redundant_projections() {
    let source = r#"class In<in T>
class Out<out T>
typealias TOut<T> = Out<T>

fun f1(a: In<in String>, b: Out<out String>, d: TOut<out String>, e: (In<in Int>) -> Out<out Int>) {}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    assert_eq!(
        errors,
        [
            (5, 14, "Projection is redundant: the corresponding type parameter of 'In<in String>' has the same variance.".to_string()),
            (5, 33, "Projection is redundant: the corresponding type parameter of 'Out<out String>' has the same variance.".to_string()),
            (5, 54, "Projection is redundant: the corresponding type parameter of 'Out<out String>' has the same variance.".to_string()),
            (5, 74, "Projection is redundant: the corresponding type parameter of 'In<in Int>' has the same variance.".to_string()),
            (5, 90, "Projection is redundant: the corresponding type parameter of 'Out<out Int>' has the same variance.".to_string()),
        ]
    );
}
