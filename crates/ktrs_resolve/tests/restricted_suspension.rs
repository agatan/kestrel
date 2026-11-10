//! Self-written regressions for FirSuspendCallChecker (including ordinary coroutine code;
//! positions and messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn restricted_receiver_identity() {
    let source = r#"import kotlin.coroutines.RestrictsSuspension
@RestrictsSuspension
open class Scope { suspend fun member() {} }
class Child : Scope()
suspend fun Scope.extension() {}
suspend fun unrelated() {}
fun restricted(block: suspend Scope.() -> Unit) {}
fun unrestricted(block: suspend () -> Unit) {}
suspend fun Scope.inside() {
    member(); extension(); this.member(); this.extension()
    run { member(); extension() }
    val alias = this
    alias.member()
    unrelated()
}
fun examples(scope: Scope) {
    restricted outer@{
        member(); extension(); this@outer.member()
        with(1) { this@outer.extension() }
        val alias = this
        alias.extension()
        unrelated()
        unrestricted { unrelated() }
    }
}
suspend fun outside(scope: Scope, child: Child) {
    scope.member()
    child.member()
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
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
    let message = "Restricted suspending functions can invoke member or extension suspending functions only on their restricted coroutine scope.";
    let expected: Vec<_> = [(11, 11), (11, 21), (13, 11), (14, 5), (21, 15), (22, 9), (27, 11), (28, 11)]
        .into_iter().map(|(line, column)| (line, column, message.to_string())).collect();
    assert_eq!(errors, expected);
}
