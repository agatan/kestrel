//! Self-written regressions for implicit return types of local class and anonymous object
//! members used before their declaration (`ReturnTypeCalculatorWithJump` with
//! `designationMapForLocalClasses`): the member is resolved on demand in the context of its
//! class body, also inside another member's lambda (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn errors(source: &str) -> Vec<(usize, String, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, String, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
            (source[..start as usize].matches('\n').count() + 1, d.factory.to_string(), source[start as usize..end as usize].to_string())
        })
        .collect();
    errors.sort();
    errors
}

#[test]
fn members_are_resolved_on_demand_in_their_class_body() {
    let source = r#"inline fun <T> myRun(block: () -> T) = block()
fun use(a: Any, b: Any): Int {
    if (a !is String) return 0
    class L {
        fun first() = second().length
        fun second() = myRun { if (b is String) b else a }
        val p = q + 1
        val q get() = third()
        fun third() = 2
    }
    val o = object {
        fun first() = myRun { if (b is String) { b.length + second() } else 0 }
        fun second() = myRun { b.length }
    }
    return L().first() + L().p + o.first()
}
"#;
    let e = |l: usize, f: &str, t: &str| (l, f.to_string(), t.to_string());
    assert_eq!(
        errors(source),
        vec![
            // The smart cast of `b` in `first` does not reach `second`, resolved from there.
            e(13, "CANNOT_INFER_PARAMETER_TYPE", "myRun"),
            e(13, "UNRESOLVED_REFERENCE", "length"),
        ]
    );
}
