//! Self-written regressions for diagnostics reported more than once at one position: every
//! `reportOn` is a diagnostic, as in FIR's collector (the getter and setter of each intersected
//! property give CANNOT_WEAKEN_ACCESS_PRIVILEGE with the same text, 4 in
//! `intersectedVisibilitiesAccessorDifferences_Huge.kt`), while kotlinc's message collector prints
//! a repeated message once. Checkers that would report one upstream diagnostic twice: the
//! constructors of a top-level class (CONFLICTING_OVERLOADS, `collectTopLevel` compares them with
//! named functions only) and annotations of `val` parameters (WRONG_ANNOTATION_TARGET,
//! `moveOrDeleteIrrelevantAnnotations`). The printed messages are kotlinc 2.4.21's.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn repeated_diagnostics_are_kept_and_printed_once() {
    let source = r#"abstract class WithProtectedVar {
    abstract protected var x: Int
    open protected var y: Int = 42
    final protected var z: Int = 42
}
interface IVar {
    var x: Int
    var y: Int
    var z: Int
}
abstract class C2 : WithProtectedVar(), IVar

@Target(AnnotationTarget.CLASS) annotation class OnClass
class D(@OnClass val x: Int)

class E {
    constructor(a: Int)
    constructor(b: Int)
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    let weaken = "Cannot weaken access privilege protected for 'accessor' in 'IVar'.";
    assert_eq!(errors.iter().filter(|e| e.2 == weaken).count(), 4, "{errors:#?}");
    let mut printed = errors.clone();
    printed.sort();
    printed.dedup();
    let e = |l: usize, c: usize, m: &str| (l, c, m.to_string());
    assert_eq!(
        printed,
        vec![
            e(11, 16, weaken),
            e(14, 9, "This annotation is not applicable to target 'value parameter'. Applicable targets: class"),
            e(17, 5, "Conflicting overloads:\nconstructor(b: Int): E"),
            e(18, 5, "Conflicting overloads:\nconstructor(a: Int): E"),
        ]
    );
    assert_eq!(errors.len(), printed.len() + 3, "{errors:#?}");
}
