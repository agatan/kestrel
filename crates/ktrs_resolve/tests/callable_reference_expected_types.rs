//! Self-written regressions for callable references resolved against their expected type:
//! overloads differing only in genericity (`::maxOf` for a `(Long, Long) -> Long` or a Java SAM
//! parameter), extension functions for extension-function and suspend function types, and
//! adapted references (vararg, defaults, coercion to `Unit`). Expectations confirmed with
//! kotlinc 2.4.21: none of these is an error.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// (factory, token) of every reported error.
fn errors(source: &str) -> Vec<(String, String)> {
    let classpath = vec![stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")];
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &classpath,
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
    .filter(|d| d.severity == Severity::Error)
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        (d.factory.into(), source[start as usize..end as usize].into())
    })
    .collect()
}

#[test]
fn generic_overloads_of_references_prefer_the_most_specific() {
    let source = r#"import java.util.function.BiFunction
import java.util.function.LongBinaryOperator

fun pick(a: Long, b: Long): Long = a
fun <T : Comparable<T>> pick(a: T, b: T): T = a

fun takeOp(op: LongBinaryOperator): Long = op.applyAsLong(1L, 2L)
fun takeFn(op: (Long, Long) -> Long): Long = op(1L, 2L)
fun <T> takeBi(f: BiFunction<T, T, T>, a: T, b: T): T = f.apply(a, b)

fun use() {
    takeOp(::pick)
    takeFn(::pick)
    takeOp(::maxOf)
    takeFn(::maxOf)
    takeBi(::maxOf, 1, 2)
    val reduced = java.util.stream.LongStream.of(1L, 2L).reduce(0L, ::maxOf)
    val f: (Long, Long) -> Long = ::maxOf
}
"#;
    assert_eq!(errors(source), Vec::<(String, String)>::new());
}

#[test]
fn extension_references_match_extension_and_suspend_function_types() {
    let source = r#"class Host(val n: Int)
fun Host.setup() {}
fun Host.compute(): Int = n
fun Host.render(x: Int): String = "$n$x"
fun plain(x: Int): Int = x

fun <R> withReceiver(f: Host.() -> R): R = Host(1).f()
fun <R> withParameter(f: (Host) -> R): R = f(Host(1))
fun withArgument(f: Host.(Int) -> String): String = Host(1).f(2)
fun <E> serve(port: Int = 80, configure: E.() -> Unit = {}, module: suspend Host.() -> Unit): Int = port
fun takeSuspend(f: suspend (Int) -> Int) {}
fun takeSuspendHost(f: suspend Host.() -> Int) {}

fun use() {
    withReceiver(Host::compute)
    withParameter(Host::compute)
    withArgument(Host::render)
    listOf(Host(3)).map(Host::compute)
    serve<String>(port = 8081, module = Host::setup)
    takeSuspend(::plain)
    takeSuspendHost(Host::compute)
    val s: suspend Host.() -> Unit = Host::setup
}
"#;
    assert_eq!(errors(source), Vec::<(String, String)>::new());
}

#[test]
fn vararg_references_are_adapted() {
    let source = r#"fun joinAll(vararg parts: String): String = parts.joinToString()
fun sumAll(first: Int, vararg rest: Int): Int = first + rest.sum()

fun takeTwo(f: (String, String) -> String) {}
fun takeArray(f: (Array<String>) -> String) {}
fun takeInts(f: (Int, Int, Int) -> Int) {}
fun <T> takeGeneric(f: (T) -> String): T? = null

fun use() {
    takeTwo(::joinAll)
    takeArray(::joinAll)
    takeInts(::sumAll)
    takeGeneric(::joinAll)
}
"#;
    assert_eq!(errors(source), Vec::<(String, String)>::new());
}

/// A member of a star-projected LHS is a copy in the scope of the captured type; its default
/// values are found through the overridden original in that same scope (the scope of its
/// dispatch receiver type `B<Captured(*)>`).
#[test]
fn references_with_defaults_on_star_projected_receivers_are_adapted() {
    let source = r#"class B<T> {
    fun foo(x: Int, y: String = ""): String = "$x$y"
}
fun <T> use() {
    val a: B<T>.(Int) -> String = B<*>::foo
    val b: (B<String>, Int) -> String = B<*>::foo
}
"#;
    assert_eq!(errors(source), Vec::<(String, String)>::new());
}

#[test]
fn reference_resolution_errors_are_reported() {
    let source = r#"class Host
fun over(a: Int) {}
fun over(a: String) {}
fun Host.ext(x: Int): Int = x
fun takeHost(f: Host.() -> Int) {}
fun takeLong(f: (Long) -> Unit) {}
fun use() {
    val x = ::over
    takeHost(Host::ext)
    takeLong(::over)
}
"#;
    let mut found = errors(source);
    found.sort();
    let expected: Vec<(String, String)> = [("INAPPLICABLE_CANDIDATE", "ext"), ("NONE_APPLICABLE", "over"), ("OVERLOAD_RESOLUTION_AMBIGUITY", "over")].iter().map(|(f, t)| (f.to_string(), t.to_string())).collect();
    assert_eq!(found, expected);
}
