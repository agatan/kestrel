//! Local functions declared inside lambda arguments are visible to later statements of the
//! lambda; `this` in an anonymous object's supertype arguments is the enclosing receiver.

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule, ResolvedProject};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(source: &str) -> ResolvedProject {
    let classpath: Vec<_> = stdlib_jar().into_iter().collect();
    let module = MemoryModule {
        name: "sample".into(),
        files: vec![("sample.kt".into(), source.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    let project = build(&[module], &classpath).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    project
}

fn assert_no_diagnostics(source: &str) {
    let project = resolve(source);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}

#[test]
fn simple_local_function_in_generic_lambda() {
    assert_no_diagnostics(r#"
fun <T> run2(block: () -> T): T = block()
fun check(a: String) {}
fun sample() = run2 {
    fun local(x: Int): String = x.toString()
    check(local(1))
}
"#);
}

#[test]
fn local_function_with_nested_capturing_lambda() {
    assert_no_diagnostics(r#"
fun <T> run2(block: () -> T): T = block()
fun capture(sink: (String) -> Unit) { sink("x") }
fun check(a: String) {}
fun sample() = run2 {
    fun local(x: Int): String {
        var sent: String? = null
        run2 {
            capture { sent = it }
        }
        return sent!! + x
    }
    check(local(1))
}
"#);
}

#[test]
fn local_declarations_with_explicit_types_in_implicitly_typed_bodies() {
    assert_no_diagnostics(r#"
fun <T> run2(block: () -> T): T = block()
class Holder {
    val size get() = run2 { fun count(): Int = 1; count() }
    val names get() = run2 {
        fun first(): String = "a"
        @Suppress("UNUSED_VARIABLE") val unused: Int = 1
        first()
    }
    fun total() = listOf(1).map { fun twice(x: Int): Int = x * 2; twice(it) }
}
val top = run2 { fun one(): Int = 1; one() }
fun outer() = run2 {
    fun String.shout(): String = uppercase()
    suspend fun later(): Int = 1
    "a".shout()
}
"#);
}

#[test]
fn local_function_with_nested_lambda_block_body() {
    assert_no_diagnostics(r#"
fun <T> run2(block: () -> T): T = block()
fun check(a: String) {}
fun sample() {
    run2 {
        fun local(x: Int): String {
            run2 { x }
            return ""
        }
        check(local(1))
    }
}
"#);
}

#[test]
fn this_in_anonymous_object_supertype_call_is_the_enclosing_object() {
    assert_no_diagnostics(r#"
open class Registry {
    open class Entry(val owner: Registry, val name: String)
    fun register(entry: Entry) {}
}
object Main : Registry() {
    init {
        register(object : Entry(this, "a") {})
    }
}
class Outer : Registry() {
    fun make(): Entry = object : Entry(this, "b") {}
}
"#);
}

#[test]
fn this_in_class_header_is_instance_access_before_super_call() {
    let project = resolve(r#"
open class Base(val value: Any)
class Derived : Base(this)
"#);
    let found: Vec<_> = project.diagnostics.iter().map(|(d, _)| d.factory).collect();
    assert_eq!(found, vec!["INSTANCE_ACCESS_BEFORE_SUPER_CALL"], "{:?}", project.diagnostics);
}
