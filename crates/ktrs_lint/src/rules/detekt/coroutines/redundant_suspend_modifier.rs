//! Port of detekt-rules-coroutines/src/main/kotlin/dev/detekt/rules/coroutines/RedundantSuspendModifier.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(RedundantSuspendModifier, "RedundantSuspendModifier", "coroutines", "The `suspend` modifier is only needed for functions that contain suspending calls.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &f in ctx.nodes(FUN) {
        let Some(suspend) = t.modifier(f, SUSPEND_KEYWORD) else { continue };
        if t.body_expression(f).is_none() || t.is_override(f) || t.has_modifier(f, ACTUAL_KEYWORD) || t.has_modifier(f, OPEN_KEYWORD) {
            continue;
        }
        if sem.declaration(f).is_some_and(|s| s.info().modality == ktrs_semantic::Modality::Open) {
            continue;
        }
        // `anyDescendantOfType<KtExpression> { it.hasSuspendCalls() }`. Suspend `iterator`/`next`
        // operators of `for` loops and suspend delegate accessors are not visible in the
        // semantic model (their calls have no source); they are not considered.
        let has_suspend_calls = t.descendants(f).any(|d| {
            matches!(t.kind(d), OPERATION_REFERENCE | REFERENCE_EXPRESSION | CALL_EXPRESSION | ARRAY_ACCESS_EXPRESSION)
                && sem.call(d).is_some_and(|c| match c.kind() {
                    ktrs_semantic::CallKind::Function => c.symbol().info().modifiers.is_suspend,
                    ktrs_semantic::CallKind::VariableAccess => c.fq_name() == "kotlin.coroutines.coroutineContext",
                    ktrs_semantic::CallKind::CallableReference => false,
                })
        });
        if !has_suspend_calls {
            let n = t.node(suspend);
            ctx.report_range(f, n.start, n.end, "Function has redundant `suspend` modifier.");
        }
    }
});

// Port of detekt-rules-coroutines/src/test/kotlin/dev/detekt/rules/coroutines/RedundantSuspendModifierSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_when_public_function_returns_expression_of_platform_type, "", r#"import kotlin.coroutines.Continuation
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine

suspend fun suspendCoroutine() = suspendCoroutine { continuation: Continuation<String> ->
    continuation.resume("string")
}

class RedundantSuspend {
    suspend fun redundantSuspend() {
        println("hello world")
    }
}"#, 1);
    typed_case!(does_not_report_when_private, "", r#"import kotlin.coroutines.Continuation
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine

suspend fun suspendCoroutine() = suspendCoroutine { continuation: Continuation<String> ->
    continuation.resume("string")
}

suspend fun doesSuspend() {
    suspendCoroutine()
}"#, 0);
    typed_case!(does_not_report_when_public_function_returns_expression_of_platform_type, "", r#"class RedundantClass {
    open suspend fun redundantSuspend() {
        println("hello world")
    }
}"#, 0);
    typed_case!(does_not_report_suspend_function_in_interface_without_body, "", r#"interface SuspendInterface {
    suspend fun empty()
}"#, 0);
    typed_case!(does_not_report_suspend_function_in_interface_with_body_8800, "", r#"interface Interface {
    suspend fun foo(): Int = 0
}

class Impl : Interface {
    override suspend fun foo(): Int {
        kotlinx.coroutines.delay(1000)
        return 1
    }
}"#, 0);
    typed_case!(does_not_report_abstract_suspend_function_in_abstract_class, "", r#"abstract class BaseClass {
    abstract suspend fun bar(): Int
}"#, 0);
    typed_case!(does_not_report_abstract_suspend_function_in_sealed_class, "", r#"sealed class SealedClass {
    abstract suspend fun bar(): Int
    class Subclass : SealedClass() {
        override suspend fun bar(): Int = 0
    }
}"#, 0);
    typed_case!(does_not_report_overridden_suspend_function, "", r#"interface SuspendInterface {
    suspend fun empty()
}

class SuspendClass : SuspendInterface {
    override suspend fun empty() {
        println("hello world")
    }
}"#, 0);
    typed_case!(does_not_report_actual_suspend_function, "", r#"expect class Foo {
    suspend fun bar()
}

actual class Foo {
    actual suspend fun bar() {}
}"#, 0);
    typed_case_ignored!("resolver gap: the calls of a for loop (`iterator`/`next`/`hasNext`) have no source in the semantic model", ignores_when_iterator_is_suspending, "", r#"class SuspendingIterator {
    suspend operator fun iterator(): Iterator<Any> = iterator { yield("value") }
}

suspend fun bar() {
    for (x in SuspendingIterator()) {
        println(x)
    }
}"#, 0);
    typed_case!(ignores_when_suspending_function_used_in_property_delegate, "", r#"class SuspendingIterator {
    suspend operator fun iterator(): Iterator<Any> = iterator { yield("value") }
}

fun coroutine(block: suspend () -> Unit) {}

suspend fun bar() {
    val lazyValue: String by lazy {
        coroutine {
            SuspendingIterator().iterator()
        }
        "Hello"
    }
}"#, 0);
    typed_case!(does_not_report_when_suspend_function_is_called_in_extension_method, "", r#"import kotlinx.coroutines.delay
suspend fun foo() { delay(1000) }
suspend fun String.bar() {
    foo()
}
suspend fun  String.baz() = foo()"#, 0);
    typed_case!(does_not_report_when_coroutinecontext_is_used, "", r#"suspend fun a() {
    kotlin.coroutines.coroutineContext
}"#, 0);
    typed_case!(does_not_report_if_a_suspending_invoke_operator_function_is_called, "", r#"class Foo {
    suspend operator fun invoke(ms: Long): Unit = kotlinx.coroutines.delay(ms)
}

suspend fun bar() {
    val foo = Foo()
    foo(1234L)
}"#, 0);
    typed_case!(does_not_report_if_a_suspending_get_operator_function_is_called, "", r#"class Foo {
    suspend operator fun get(ms: Long): Unit = kotlinx.coroutines.delay(ms)
}

suspend fun bar() {
    val foo = Foo()
    foo[1234L]
}"#, 0);
    typed_case!(does_not_report_if_a_suspending_set_operator_function_is_called, "", r#"class Foo {
    suspend operator fun set(key: String, value: Long): Unit = kotlinx.coroutines.delay(value)
}

suspend fun bar() {
    val foo = Foo()
    foo["key"] = 1234L
}"#, 0);
    typed_case!(does_not_report_if_a_suspending_lambda_is_called, "", r#"suspend fun bar(foo: suspend () -> Unit) {
    foo()
}"#, 0);

}
