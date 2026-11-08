//! Lambdas and anonymous functions as call arguments: return expressions, delegated
//! constructor calls and augmented assignments.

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
fn anonymous_function_argument_has_function_type() {
    assert_no_diagnostics(r#"
fun accept(block: (Int) -> String): String = block(1)
fun sample(): String = accept(fun(value: Int): String { return value.toString() })
"#);
}

#[test]
fn lambda_with_only_non_local_returns_has_nothing_return_type() {
    assert_no_diagnostics(r#"
inline fun <T> evaluate(block: () -> T): T = block()
fun sample(): String = evaluate { return "done" }
fun choose(value: String?): String? = value?.let { return it }
class Holder {
    val value: String
        get() = evaluate {
            if (true) return "first"
            return "second"
        }
}
"#);
}

#[test]
fn augmented_assignment_completes_nested_lambda_arguments() {
    assert_no_diagnostics(r#"
fun sample() {
    val values = mutableListOf<Int>()
    values += listOf(1).map { it + 1 }
}
"#);
}

#[test]
fn non_local_return_lambda_in_block_body() {
    assert_no_diagnostics("inline fun <T> evaluate(block: () -> T): T = block()\nfun sample(): String { return evaluate { return \"done\" } }\n");
}

#[test]
fn non_local_return_lambda_with_concrete_return_type() {
    assert_no_diagnostics("inline fun evaluate(block: () -> String): String = block()\nfun sample(): String = evaluate { return \"done\" }\n");
}

#[test]
fn lambda_with_non_local_return_and_last_expression() {
    assert_no_diagnostics("inline fun <T> evaluate(block: () -> T): T = block()\nfun sample(b: Boolean): String = evaluate { if (b) return \"done\"; \"x\" }\n");
}

#[test]
fn non_local_return_lambda_in_expression_body() {
    assert_no_diagnostics("inline fun <T> evaluate(block: () -> T): T = block()\nfun sample(): String = evaluate { return \"done\" }\n");
}

#[test]
fn lambda_in_delegated_constructor_call_argument() {
    assert_no_diagnostics(r#"
class Index private constructor(private val byKey: Map<String, Int>) {
    constructor(values: Collection<Int>) : this(values.associateBy { it.toString() })
    fun find(key: String): Int? = byKey[key]
}
"#);
}

/// An unresolved receiver makes the call inapplicable; the lambda of the inner call is still
/// analyzed (no missing control flow graph).
#[test]
fn plus_assign_with_error_typed_lambda_call_argument() {
    resolve(r#"
fun sample(xs: List<Missing>) {
    val out: MutableList<String> = mutableListOf()
    out += xs.map { "" }
}
"#);
}

#[test]
fn build_list_of_local_data_class_in_local_function() {
    assert_no_diagnostics(r#"
fun sample(): Int {
    data class State(val size: Int, val log: List<Int>)
    var total = 0
    fun explore(state: State, depth: Int) {
        if (depth == 0) return
        val nextStates = buildList {
            add(State(state.size + 1, state.log + 1))
            if (state.size > 0) {
                add(state.copy(log = state.log + 2))
            }
        }
        for (next in nextStates) {
            total += next.log.size + next.size
            explore(next, depth - 1)
        }
    }
    explore(State(0, emptyList()), 3)
    return total
}
"#);
}

#[test]
fn build_list_with_data_class_copy() { assert_no_diagnostics("data class St(val n: Int)\nfun f(s: St): Int { val xs = buildList { add(St(1)); add(s.copy(n = 2)) }; return xs.first().n }\n"); }
#[test]
fn build_list_with_only_data_class_copy() { assert_no_diagnostics("data class St(val n: Int)\nfun f(s: St): Int { val xs = buildList { add(s.copy(n = 2)) }; return xs.first().n }\n"); }
#[test]
fn build_list_with_local_data_class_copy() { assert_no_diagnostics("fun f(): Int { data class St(val n: Int)\n val s = St(0)\n val xs = buildList { add(St(1)); add(s.copy(n = 2)) }; return xs.first().n }\n"); }
#[test]
fn build_list_in_local_function_with_local_data_class_copy() { assert_no_diagnostics("fun f(): Int { data class St(val n: Int)\n fun g(s: St): Int { val xs = buildList { add(s.copy(n = 2)) }; return xs.first().n }\n return g(St(0)) }\n"); }
#[test]
fn copy_of_local_data_class() { assert_no_diagnostics("fun f(): Int { data class St(val n: Int)\n val s = St(0)\n val x = s.copy(n = 2)\n return x.n }\n"); }
#[test]
fn copy_of_local_data_class_as_argument() { assert_no_diagnostics("fun f(): Int { data class St(val n: Int)\n val s = St(0)\n val x = listOf(s.copy(n = 2))\n return x.first().n }\n"); }
#[test]
fn copy_of_same_named_local_data_classes() {
    assert_no_diagnostics("fun f(): Int { data class St(val n: Int)\n return St(0).copy(n = 1).n }\nfun g(): String { data class St(val s: String)\n return St(\"\").copy(s = \"x\").s }\n");
}

#[test]
fn nested_lambda_in_lambda_of_supertype_constructor_call() {
    assert_no_diagnostics(r#"
open class Finder<K, V>(val fetch: (Set<K>, Int) -> Map<K, V>)
class Code(val value: String)
class Repo { fun find(codes: List<String>, at: Int): List<String> = codes }
class CodeFinder(repository: Repo) : Finder<Code, String>(
    fetch = { keys, at ->
        repository.find(keys.map { it.value }, at).associateBy { Code(it) }
    },
)
"#);
}


#[test]
fn local_delegated_variables_infer_through_the_delegate_session() {
    // `getValue` and the variable type take part in the inference of the delegate expression.
    assert_no_diagnostics(r#"
class Box<T>(val v: T) { operator fun getValue(r: Any?, p: kotlin.reflect.KProperty<*>): T = v }
fun <T> box(): Box<T> = TODO()
fun explicit(): Int { val x: String by box(); return x.length }
fun lazyInt(): Int { val y by lazy { 1 }; return y.inc() }
fun lazyString(): Int { val z by lazy { "a" }; return z.length }
class R<T>(val v: T) { operator fun getValue(t: Any?, p: kotlin.reflect.KProperty<*>): T = v }
class P<T>(val v: T) { operator fun provideDelegate(t: Any?, p: kotlin.reflect.KProperty<*>): R<T> = R(v) }
fun provided(): Int { val w by P("s"); return w.length }
"#);
}

