//! Self-written regressions for FirSuspendCallChecker (including ordinary coroutine code;
//! positions and messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn suspend_call_contexts() {
    let source = r#"import kotlin.coroutines.coroutineContext
suspend fun pause() {}
fun launch(block: suspend () -> Unit) {}
fun runBlocking(block: suspend () -> Unit) {}
suspend fun withContext(block: suspend () -> Unit) {}
fun flow(block: suspend () -> Unit) {}
inline fun direct(block: () -> Unit) = block()
inline fun crossed(crossinline block: () -> Unit) = block()
inline fun boxed(noinline block: () -> Unit) = block()
fun regular(block: () -> Unit) = block()
fun invalid() { pause(); coroutineContext }
suspend fun good() {
    pause()
    listOf(1).forEach { pause() }
    listOf(1).map { pause() }
    run { pause() }; 1.let { pause() }
    direct { pause() }
    launch { pause() }; withContext { pause() }
    val block: suspend () -> Unit = { pause(); coroutineContext }
    block()
    val reference = ::pause
    reference()
}
fun builders() { launch { pause() }; runBlocking { pause() }; flow { pause() } }
suspend fun invalidNested() {
    regular { pause() }
    crossed { pause() }
    boxed { pause() }
    fun local() { pause() }
    val ordinary = { pause() }
}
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
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    assert_eq!(errors, vec![
        (11, 17, "Suspend function 'suspend fun pause(): Unit' can only be called from a coroutine or another suspend function.".into()),
        (11, 26, "Suspend property 'val coroutineContext: CoroutineContext' can only be accessed from a coroutine or suspend function.".into()),
        (26, 15, "Suspension functions can only be called within coroutine body.".into()),
        (27, 15, "Suspension functions can only be called within coroutine body.".into()),
        (28, 13, "Suspension functions can only be called within coroutine body.".into()),
        (29, 19, "Suspension functions can only be called within coroutine body.".into()),
        (30, 22, "Suspension functions can only be called within coroutine body.".into()),
    ]);
}
