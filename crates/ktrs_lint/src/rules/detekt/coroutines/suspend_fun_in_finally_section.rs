//! Port of detekt's SuspendFunInFinallySection (Apache-2.0, detekt contributors).
use ktrs_syntax::kind::SyntaxKind::*;
use crate::psi::Psi;

crate::simple_typed_rule!(SuspendFunInFinallySection, "SuspendFunInFinallySection", "coroutines", "Suspend functions should not be called from a 'finally' section without using 'NonCancellable' context as they won't execute if parent coroutine scope is cancelled.", false, |ctx, sem, meta| {
    let t = ctx.tree;
    for &finally in ctx.nodes(FINALLY) {
        for call in t.descendants(finally).filter(|n| t.kind(*n) == CALL_EXPRESSION) {
            if !sem.call(call).is_some_and(|c| c.symbol().info().modifiers.is_suspend) { continue; }
            let context = std::iter::once(call).chain(t.ancestors(call)).take_while(|n| *n != finally)
                .filter(|n| t.kind(*n) == CALL_EXPRESSION)
                .find(|n| sem.call(*n).is_some_and(|c| c.fq_name() == "kotlinx.coroutines.withContext"));
            let protected = context.and_then(|c| t.value_arguments(c).first().copied())
                .and_then(|a| t.argument_expression(a)).and_then(|a| sem.expression_type(a))
                .is_some_and(|ty| ty.is_class("kotlinx.coroutines.NonCancellable"));
            if !protected { ctx.report(t.callee_expression(call).unwrap_or(call), meta.description); }
        }
    }
});

#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(report_unwrapped_suspend_function_in_finally_section_1, "", r#"import kotlinx.coroutines.*

fun main(): Unit = runBlocking {
    launch {
        try {
            yield()
        } finally {
            test()
            val p = test()
        }
    }
}

suspend fun test() { yield() }"#, 2);
    typed_case!(does_not_report_wrapped_suspend_function_in_finally_section_2, "", r#"import kotlinx.coroutines.*

typealias NC = NonCancellable

fun main(): Unit = runBlocking {
    launch {
        try {
            yield()
        } finally {
            withContext(NonCancellable) { test() }
            // Alias argument
            withContext(NC) { test() }
        }
    }
}

suspend fun test() { yield() }"#, 0);
    typed_case!(report_wrapped_suspend_function_in_finally_section_with_different_context_3, "", r#"import kotlinx.coroutines.*

fun main(): Unit = runBlocking {
    launch {
        try {
            yield()
        } finally {
            withContext(Dispatchers.Default) { test() }
        }
    }
}

suspend fun test() { yield() }"#, 2);
    typed_case!(does_not_report_ordinary_function_in_finally_section_4, "", r#"import kotlinx.coroutines.*

fun main(): Unit = runBlocking {
    launch {
        try {
            yield()
        } finally {
            test()
        }
    }
}

fun test() { println(".") }"#, 0);
    typed_case!(my_test_5, "", r#"import kotlinx.coroutines.*
import kotlin.coroutines.*

fun main(): Unit = runBlocking {
    launch {
        try {
            yield()
        } finally {
            // Nested calls. I don't see a way to implement it 
            // (e.g. call made to external library that provides non-cancellable context)
            suspend fun wrapper(b: suspend () -> Unit) = withContext(NonCancellable) { b() }
            wrapper { test() }

            // Lambda
            // New coroutine still will be cancelled if launched in cancelled context
            val lambda: suspend (suspend () -> Unit) -> Unit = { block -> launch { block() } } 
            withContext(NonCancellable) { lambda { test() } }
        }
    }
}

suspend fun test() { yield() }"#, 3);
}
