//! Port of detekt's SuspendFunSwallowedCancellation (Apache-2.0, detekt contributors).
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree, kind::SyntaxKind::*};
use crate::psi::Psi;

crate::simple_typed_rule!(SuspendFunSwallowedCancellation, "SuspendFunSwallowedCancellation", "coroutines", "CancellationException must be specially handled and re-thrown in a suspending context.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
            if sem.call(call).is_some_and(|c| c.fq_name() == "kotlin.runCatching") && contains_suspend(t, sem, call, call) {
            ctx.report(t.callee_expression(call).unwrap_or(call), "The `runCatching` has suspend call inside. You should either use specific `try-catch` only catching exception that you are expecting or rethrow the `CancellationException` if already caught.");
        }
    }
    let Some(cancellation) = sem.class_type("java.util.concurrent.CancellationException") else { return };
    for &expr in ctx.nodes(TRY) {
        let function = t.ancestors(expr).find(|n| matches!(t.kind(*n), FUN | FUNCTION_LITERAL));
        let suspending = function.is_some_and(|f| {
            if t.kind(f) == FUN { return sem.declaration(f).is_some_and(|s| s.info().modifiers.is_suspend); }
            // Lambda literals acquire suspendness from their contextual function type.
            t.parent(f).and_then(|lambda| sem.expression_type(lambda)).is_some_and(|ty| ty.is_suspend_function_type())
        });
        let Some(body) = t.first_child_of_kind(expr, BLOCK) else { continue };
        if !suspending || !contains_suspend(t, sem, body, body) { continue; }
        for catch in t.children(expr).filter(|n| t.kind(*n) == CATCH) {
            let Some(parameter) = t.descendants(catch).find(|n| t.kind(*n) == VALUE_PARAMETER) else { continue };
            let Some(ty) = t.first_child_of_kind(parameter, TYPE_REFERENCE).and_then(|r| sem.type_reference(r)) else { continue };
            if !cancellation.is_subtype_of_type(ty) { continue; }
            let statements = t.first_child_of_kind(catch, BLOCK).map(|b| t.block_statements(b)).unwrap_or_default();
            let rethrown = statements.first().filter(|n| t.kind(**n) == THROW)
                .and_then(|n| t.first_expression_child(*n)).filter(|n| t.kind(*n) == REFERENCE_EXPRESSION)
                .and_then(|n| sem.reference(n)).zip(sem.declaration(parameter)).is_some_and(|(a,b)| a == b);
            let ensured = statements.first().filter(|n| t.kind(**n) == IF).is_some_and(|if_| {
                let Some(condition) = t.if_condition(*if_).filter(|n| t.kind(*n) == IS_EXPRESSION) else { return false };
                let reference = t.first_expression_child(condition).filter(|n| t.kind(*n) == REFERENCE_EXPRESSION);
                let same_name = reference.is_some_and(|n| Some(t.node_text(n)) == t.name(parameter));
                let same_type = t.first_child_of_kind(condition, TYPE_REFERENCE).and_then(|r| sem.type_reference(r)).is_some_and(|ty| ty.is_class("java.util.concurrent.CancellationException") && !ty.can_be_null());
                same_name && same_type && t.if_then(*if_).filter(|n| t.kind(*n) == DOT_QUALIFIED_EXPRESSION).is_some_and(|q| {
                    t.receiver_expression(q).is_some_and(|r| t.node_text(r) == "currentCoroutineContext()")
                        && t.selector_expression(q).is_some_and(|s| t.node_text(s) == "ensureActive()")
                })
            });
            if !rethrown && !ensured { ctx.report(catch, "You should always catch and re-throw CancellationExceptions in a try block from a suspending function. The exception should be re-thrown immediately after catching it - it's intended to completely kill any running jobs in your coroutine."); }
            break;
        }
    }
});

fn contains_suspend(t: &SyntaxTree, sem: Semantic<'_>, node: NodeId, root: NodeId) -> bool {
    if t.kind(node) == FOR && sem.for_loop_calls(node).iter().any(|c| c.symbol().info().modifiers.is_suspend) { return true; }
    // Inspect the call itself before deciding whether its arguments can be traversed.
    if node != root && matches!(t.kind(node), CALL_EXPRESSION | BINARY_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION | ARRAY_ACCESS_EXPRESSION | OPERATION_REFERENCE | BINARY_WITH_TYPE | IS_EXPRESSION)
        && sem.call(node).is_some_and(|c| c.symbol().info().modifiers.is_suspend) { return true; }
    if t.kind(node) == REFERENCE_EXPRESSION && sem.call(node).is_some_and(|c| c.fq_name() == "kotlin.coroutines.coroutineContext") { return true; }
    if node != root && t.kind(node) == CALL_EXPRESSION && !sem.call(node).is_some_and(|c| c.fq_name() != "kotlin.runCatching" && c.symbol().info().modifiers.is_inline) { return false; }
    if matches!(t.kind(node), VALUE_ARGUMENT | LAMBDA_ARGUMENT) {
        let Some(call) = t.ancestors(node).find(|n| t.kind(*n) == CALL_EXPRESSION).and_then(|n| sem.call(n)) else { return false };
        let Some(argument) = t.argument_expression(node) else { return false };
        let parameters = call.symbol().value_parameters();
        if !call.arguments().iter().find(|a| a.node == argument).and_then(|a| parameters.get(a.parameter as usize)).is_some_and(|p| !p.is_crossinline && !p.is_noinline) { return false; }
    }
    t.children(node).any(|child| contains_suspend(t, sem, child, root))
}

#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(does_report_if_swallowing_generic_exception_in_suspend_fun_1, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: Exception) {
        // Exception is a super class of CancellationException, so this counts as swallowing
    }
}"#, 1);
    typed_case!(does_report_if_swallowing_generic_java_exception_in_suspend_fun_2, "", r#"suspend fun foo() {
    try {
        kotlinx.coroutines.delay(1000L)
    } catch (e: java.lang.Exception) {
        // Exception is a super class of CancellationException, so this counts as swallowing
    }
}"#, 1);
    typed_case!(does_report_if_swallowing_generic_kotlin_throwable_in_suspend_fun_9185_3, "", r#"suspend fun foo() {
    try {
        kotlinx.coroutines.delay(1000L)
    } catch (e: kotlin.Throwable) {
        // Throwable is a super class of CancellationException, so this counts as swallowing
    }
}"#, 1);
    typed_case!(doesnt_report_if_only_catching_a_non_superclass_4, "", r#"import kotlinx.coroutines.delay

class SomeOtherException : Exception()

suspend fun foo() {
    try {
      delay(1000L)
    } catch (e: SomeOtherException) {
        // handle error
    }
}"#, 0);
    typed_case!(doesnt_report_if_the_try_catch_block_is_not_in_a_suspending_context_5, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

fun foo() {
    try {
        Thread.sleep(1000L)
    } catch (e: IllegalStateException) {
        // this would be flagged if we were in a suspending context
    }
}"#, 0);
    typed_case!(doesnt_report_if_cancellationexception_is_caught_and_rethrown_immediately_6, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        throw e
    }
}"#, 0);
    typed_case!(doesnt_report_if_superclass_is_caught_and_rethrown_immediately_7, "", r#"import kotlinx.coroutines.delay

class SomeOtherException : Exception()

suspend fun foo() {
    try {
        delay(5_000)
    } catch (e: SomeOtherException) {
        // handle error
    } catch (e: IllegalStateException) {
        // superclass of CancellationException, so this is fine 
        throw e
    } catch (e: Exception) {
        // handle other error cases
    }
}"#, 0);
    typed_case!(does_report_if_cancellationexception_is_caught_anonymously_8, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (_: CancellationException) {
        // do nothing?
    }
}"#, 1);
    typed_case!(does_report_if_cancellationexception_is_caught_but_an_exception_with_a_shadowed_name_is_rethrown_9, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        val e = Exception() // shadowed name, not propagating the right thing!
        throw e
    }
}"#, 1);
    typed_case!(does_report_if_cancellationexception_is_caught_but_only_rethrown_after_a_suspending_call_10, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun performLongRunningWork() = delay(1_000_000_000L)

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        performLongRunningWork()
        throw e
    }
}"#, 1);
    typed_case!(does_report_if_cancellationexception_is_caught_but_only_rethrown_after_a_non_suspending_call_11, "", r#"import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        TimeUnit.SECONDS.sleep(1_000_000_000L)
        throw e
    }
}"#, 1);
    typed_case!(does_report_if_cancellationexception_is_caught_but_only_rethrown_after_doing_some_other_work_12, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

private fun longRunningCalculation(): Int = 1 + 2

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        val result = longRunningCalculation() 
        println("Result = " + result)
        throw e
    }
}"#, 1);
    typed_case!(does_report_if_cancellationexception_is_caught_but_not_rethrown_13, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        // Not re-thrown - this gets flagged
    } catch (e: Exception) {
        // Other error handling
    }
}"#, 1);
    typed_case!(does_report_if_cancellationexception_is_caught_after_a_supertype_exception_14, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: IllegalStateException) {
        // handle error case
    } catch (e: CancellationException) {
        // never reached!
        throw e
    }
}"#, 1);
    typed_case!(doesnt_report_if_cancellationexception_is_caught_after_an_unrelated_exception_type_15, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

class SomeOtherException : Exception()

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: SomeOtherException) {
        // handle error case
    } catch (e: CancellationException) {
        throw e
    }
}"#, 0);
    typed_case!(does_report_if_cancellationexception_is_caught_but_a_different_exception_is_re_thrown_16, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

class WrapperException(val e: CancellationException) : Exception()

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: CancellationException) {
        throw WrapperException(e)
    }
}"#, 1);
    typed_case!(doesn_t_report_if_a_cancellationexception_super_class_is_caught_and_re_thrown_17, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: IllegalStateException) {
        // IllegalStateException is a superclass of CancellationException
        throw e
    }
}"#, 0);
    typed_case!(does_report_if_catching_anonymously_from_inside_launch_block_18, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

fun foo() {
  GlobalScope.launch {
    try {
       delay(1_000)
    } catch (_: Exception) {
        // general error handling
    }
  }
}"#, 1);
    typed_case!(does_report_suspend_function_call_in_runcatching_19, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    runCatching {
        delay(1000L)
    }
}"#, 1);
    typed_case!(does_report_for_in_case_of_nested_runcatching_20, "", r#"import kotlinx.coroutines.delay

suspend fun bar() = delay(2000)

suspend fun foo() {
    runCatching {
        delay(1000L)
        runCatching { 
            bar()
        }
    }
}"#, 2);
    typed_case!(does_report_for_in_case_of_nested_runcatching_with_suspend_fun_call_in_inner_runcatching_21, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

suspend fun bar() = delay(2000)

suspend fun foo() {
    runCatching {
        MainScope().launch { 
            delay(1000L)
            runCatching { 
                bar()
            }
        }
    }
}"#, 1);
    typed_case!(does_report_for_in_case_of_nested_runcatching_with_suspend_fun_call_in_outer_runcatching_22, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

suspend fun bar() = delay(2000)

suspend fun foo() {
    runCatching {
        delay(1000L)
        runCatching {
            MainScope().launch { 
                bar()
            }
        }
    }
}"#, 1);
    typed_case!(does_report_for_delay_in_suspend_functions_23, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    runCatching {
        delay(1000L)
    }
}"#, 1);
    typed_case!(does_report_for_coroutinecontext_in_suspend_functions_24, "", r#"import kotlinx.coroutines.delay
import kotlin.coroutines.coroutineContext

suspend fun foo() {
    runCatching {
        coroutineContext    
    }
}"#, 1);
    typed_case!(does_not_report_no_suspending_function_is_used_inside_runblocking_25, "", r#"@Suppress("RedundantSuspendModifier")
suspend fun foo() {
    runCatching {
        Thread.sleep(1000L)
    }
}"#, 0);
    typed_case!(does_report_when_when_is_used_in_result_26, "", r#"import kotlinx.coroutines.delay
suspend fun bar() = delay(1000L)
suspend fun foo(): Result<*> {
    val result = runCatching { bar() }
    when(result.isSuccess) {
        true -> TODO()
        false -> TODO()
    }
    return result
}"#, 1);
    typed_case!(does_report_when_onsuccess_is_used_in_result_27, "", r#"import kotlinx.coroutines.delay
suspend fun bar() = delay(1000L)
suspend fun foo() {
    runCatching { bar() }.onSuccess { 
        TODO()
    }
}"#, 1);
    typed_case!(does_report_when_runcatching_is_used_as_function_expression_28, "", r#"import kotlinx.coroutines.delay
suspend fun bar() = delay(1000L)
suspend fun foo() = runCatching { bar() }"#, 1);
    typed_case!(does_report_when_suspend_fun_is_called_inside_inline_function_29, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    runCatching {
        listOf(1L, 2L, 3L).map {
            delay(it)
        }
    }
}"#, 1);
    typed_case!(does_not_report_when_lambda_in_non_suspending_inline_function_is_passed_as_crossinline_30, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

inline fun <R> foo(crossinline block: suspend () -> R) = MainScope().launch {
    block()
}
suspend fun bar() {
    runCatching {
        foo {
            delay(1000L)
        }
    }
}"#, 0);
    typed_case!(does_report_when_lambda_in_suspend_inline_function_is_passed_as_crossinline_31, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

suspend inline fun <R> foo(crossinline block: suspend () -> R) = block()
suspend fun bar() {
    runCatching {
        foo {
            delay(1000L)
        }
    }
}"#, 1);
    typed_case!(does_not_report_when_lambda_parameter_chain_has_noinline_function_call_32, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

inline fun <R> inline(block: () -> R) = block()
fun <R> noInline(block: suspend () -> R) = MainScope().launch { block() }

suspend fun bar() {
    runCatching {
        inline {
            noInline {
                inline {
                    delay(1000)
                }
            }

        }
    }
}"#, 0);
    typed_case!(does_report_when_lambda_parameter_chain_has_all_inlined_function_call_33, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

inline fun <R> inline(block: () -> R) = block()

suspend fun bar() {
    runCatching {
        inline {
            inline {
                delay(1000)
            }
        }
    }
}"#, 1);
    typed_case!(does_not_report_when_lambda_in_non_suspending_inline_function_is_passed_as_noinline_34, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

inline fun <R> foo(noinline block: suspend () -> R) = MainScope().launch {
    block()
}
suspend fun suspendFun() = delay(1000)
suspend fun bar() {
    runCatching {
        foo {
            delay(1000L)
        }

        val baz = suspend {
            delay(1000L)
        }
        foo(baz)
        foo(::suspendFun)
    }
}"#, 0);
    typed_case!(does_report_when_lambda_in_suspend_inline_function_is_passed_as_noinline_35, "", r#"import kotlinx.coroutines.delay

suspend inline fun <R> foo(noinline block: suspend () -> R) = block()
suspend fun bar() {
    runCatching {
        foo {
            delay(1000L)
        }
    }
}"#, 1);
    typed_case!(does_report_when_suspend_fun_is_called_as_extension_function_36, "", r#"import kotlinx.coroutines.delay
@Suppress("RedundantSuspendModifier")
suspend fun List<Long>.await() = delay(this.size.toLong())

suspend fun foo() {
    runCatching {
        listOf(1L, 2L, 3L).await()
    }
}"#, 1);
    typed_case!(does_report_when_inside_inline_function_with_noinline_and_cross_inline_parameters_in_same_order_37, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

inline fun foo(
    noinline noinlineBlock: suspend () -> Unit,
    inlineBlock: () -> Unit,
    crossinline crossinlineBlock: suspend () -> Unit,
) = inlineBlock().toString() + MainScope().launch {
    noinlineBlock()
} + runBlocking {
    crossinlineBlock()
}.toString()

suspend fun bar() {
    runCatching {
        foo(
            noinlineBlock = {
                delay(2000L)
            },
            inlineBlock = { delay(1000L) },
        ) {

        }
    }
}"#, 1);
    typed_case!(does_report_when_inside_inline_function_with_noinline_and_cross_inline_parameters_not_in_same_order_38, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

inline fun foo(
    noinline noinlineBlock: suspend () -> Unit,
    inlineBlock: () -> Unit,
    crossinline crossinlineBlock: suspend () -> Unit,
) = inlineBlock().toString() + MainScope().launch {
    noinlineBlock()
} + runBlocking {
    crossinlineBlock()
}.toString()

suspend fun bar() {
    runCatching {
        foo(
            inlineBlock = { delay(1000L) },
            noinlineBlock = {
                delay(2000L)
            },
        ) {

        }
    }
}"#, 1);
    typed_case!(does_report_when_suspend_fun_in_for_subject_is_used_39, "", r#"@Suppress("RedundantSuspendModifier")
suspend fun bar() = 10

suspend fun foo() {
    runCatching {
        for (i in 1..bar()) {
            println(i)
        }
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspendcancellablecoroutine_40, "", r#"import kotlinx.coroutines.delay
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume

suspend fun foo() {
    runCatching {
        suspendCancellableCoroutine {
            it.resume(Unit)
        }
    }
}"#, 1);
    typed_case!(does_report_in_case_suspend_callable_reference_is_invoked_41, "", r#"import kotlinx.coroutines.delay

suspend fun bar() = delay(1000)
suspend fun foo() {
    runCatching {
        ::bar.invoke()
    }
}"#, 1);
    typed_case!(does_report_in_case_suspend_local_function_is_invoked_42, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    suspend fun localFun() = delay(1000L)
    runCatching {
        localFun()
    }
}"#, 1);
    typed_case!(does_not_report_coroutine_is_launched_43, "", r#"import kotlinx.coroutines.delay
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

suspend fun foo() {
    runCatching {
        MainScope().launch {
            delay(1000L)
        }
    }
}"#, 0);
    typed_case!(does_report_when_job_is_joined_44, "", r#"import kotlinx.coroutines.delay
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

suspend fun foo() {
    runCatching {
        MainScope().launch {
            delay(1000L)
        }.join()
    }
}"#, 1);
    typed_case!(does_not_report_async_is_used_45, "", r#"import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.MainScope

suspend fun foo() {
    runCatching {
        MainScope().async {
            delay(1000L)
        }
    }
}"#, 0);
    typed_case!(does_report_async_is_awaited_46, "", r#"import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.MainScope

suspend fun foo() {
    runCatching {
        @Suppress("RedundantAsync")
        MainScope().async {
            delay(1000L)
        }.await()
    }
}"#, 1);
    typed_case!(does_not_report_when_suspend_fun_is_called_inside_runblocking_47, "", r#"import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking

suspend fun foo() {
    runCatching {
        runBlocking {
            delay(1000L)
        }
    }
}"#, 0);
    typed_case!(does_report_when_suspend_fun_is_called_in_string_interpolation_48, "", r#"import kotlinx.coroutines.delay
@Suppress("RedundantSuspendModifier")
suspend fun foo() {
    runCatching {
        val string = "${delay(1000)}"
    }
}"#, 1);
    typed_case!(does_not_report_when_no_suspend_function_is_called_49, "", r#"import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class CountryRepositoryImpl() {
    suspend fun loadCountries(): List<String> =
        withContext(Dispatchers.IO) {
            val countries = try {
                listOf("1")
            } catch (e: Exception) {
                emptyList()
            }
            val result = countries.map {
                it.uppercase()
            }
            result
        }
}"#, 0);
    typed_case!(does_not_report_when_no_suspend_function_is_called_for_overridden_method_50, "", r#"import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

interface CountryRepository {
    suspend fun loadCountries(): List<String>
}

class CountryRepositoryImpl() : CountryRepository {
    override suspend fun loadCountries(): List<String> =
        withContext(Dispatchers.IO) {
            val countries = try {
                listOf("1")
            } catch (e: Exception) {
                emptyList()
            }
            val result = countries.map {
                it.uppercase()
            }
            result
        }
}"#, 0);
    typed_case!(does_not_report_when_suspend_call_is_inside_the_suspend_trailing_block_51, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext

class CountryRepositoryImpl() {
    fun blockingCall(block: suspend () -> Unit) = runBlocking { block() }
    suspend fun loadCountries(): List<String> =
        withContext(Dispatchers.IO) {
            val countries = try {
                blockingCall { delay(1000L) }
                listOf("1")
            } catch (e: Exception) {
                emptyList()
            }
            val result = countries.map {
                it.uppercase()
            }
            result
        }
}"#, 0);
    typed_case!(reports_when_suspend_call_is_inside_the_inline_function_52, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext

class CountryRepositoryImpl() {
    inline fun blockingCall(block: () -> Unit) = block()
    suspend fun loadCountries(): List<String> =
        withContext(Dispatchers.IO) {
            val countries = try {
                blockingCall { delay(1000L) }
                listOf("1")
            } catch (e: Exception) {
                emptyList()
            }
            val result = countries.map {
                it.uppercase()
            }
            result
        }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_invoked_operator_53, "", r#"import kotlinx.coroutines.delay

class C {
    suspend operator fun invoke() = delay(1000L)
}

suspend fun foo() {
    runCatching {
        C()()
        C().invoke()
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_inc_and_dec_operator_54, "", r#"@Suppress("RedundantSuspendModifier")
class OperatorClass {
    suspend operator fun inc(): OperatorClass = OperatorClass()
    suspend operator fun dec(): OperatorClass = OperatorClass()
}

suspend fun foo() {
    runCatching {
        var operatorClass = OperatorClass()
        operatorClass++
    }
    runCatching {
        var operatorClass = OperatorClass()
        operatorClass--
    }
}"#, 2);
    typed_case!(does_report_in_case_of_suspend_inc_and_dec_operators_called_as_function_55, "", r#"@Suppress("RedundantSuspendModifier")
class OperatorClass {
    suspend operator fun inc(): OperatorClass = OperatorClass()
    suspend operator fun dec(): OperatorClass = OperatorClass()
}

suspend fun foo() {
    runCatching {
        val operatorClass = OperatorClass()
        operatorClass.inc()
    }
    runCatching {
        val operatorClass = OperatorClass()
        operatorClass.dec()
    }
}"#, 2);
    typed_case!(does_report_in_case_of_suspend_not_operator_56, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun not() = false
}

suspend fun foo() {
    runCatching {
        val operatorClass = OperatorClass()
        println(!operatorClass)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_unaryplus_operator_57, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun unaryPlus() = OperatorClass()
}

suspend fun foo() {
    runCatching {
        val operatorClass = OperatorClass()
        println(+operatorClass)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_plus_operator_58, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun plus(test: OperatorClass) = test
}

suspend fun foo() {
    runCatching {
        val operatorClass1 = OperatorClass()
        val operatorClass2 = OperatorClass()
        println(operatorClass1 + operatorClass2)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_div_operator_59, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun div(value: Int) = OperatorClass()
}

suspend fun foo() {
    runCatching {
        val operatorClass = OperatorClass()
        println(operatorClass / 2)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_compareto_operator_60, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun compareTo(operatorClass: OperatorClass) = 0
}

suspend fun foo() {
    runCatching {
        val operatorClass1 = OperatorClass()
        val operatorClass2 = OperatorClass()
        println(operatorClass1 < operatorClass2)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_plusassign_operator_61, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun plusAssign(operatorClass: OperatorClass) { }
}

suspend fun foo() {
    runCatching {
        val operatorClass1 = OperatorClass()
        val operatorClass2 = OperatorClass()
        operatorClass1 += (operatorClass2)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_plus_called_as_plusassign_operator_62, "", r#"class C
@Suppress("RedundantSuspendModifier")
suspend operator fun C.plus(i: Int): C = TODO()

suspend fun f() {
    runCatching {
        var x = C()
        x += 1
    }

}"#, 1);
    typed_case!(does_report_in_case_of_suspend_plus_called_as_an_infix_function_63, "", r#"class C
@Suppress("RedundantSuspendModifier")
suspend infix operator fun C.plus(i: Int): C = TODO()

suspend fun f() {
    runCatching {
        var x = C()
        x = x plus 1
    }

}"#, 1);
    typed_case!(does_report_in_case_of_suspend_divassign_operator_64, "", r#"import kotlinx.coroutines.delay
class OperatorClass {
    suspend operator fun divAssign(operatorClass: OperatorClass) {
        delay(1000)
    }
}

suspend fun foo() {
    runCatching {
        val operatorClass1 = OperatorClass()
        val operatorClass2 = OperatorClass()
        operatorClass1 /= (operatorClass2)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_rangeto_operator_65, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun rangeTo(operatorClass: OperatorClass) = OperatorClass()
}

suspend fun foo() {
    runCatching {
        val operatorClass1 = OperatorClass()
        val operatorClass2 = OperatorClass()
        println(operatorClass1..operatorClass2)
    }
}"#, 1);
    typed_case!(does_report_in_case_of_suspend_times_operator_66, "", r#"class OperatorClass {
    @Suppress("RedundantSuspendModifier")
    suspend operator fun times(operatorClass: OperatorClass) = OperatorClass()
}

suspend fun foo() {
    runCatching {
        val operatorClass1 = OperatorClass()
        val operatorClass2 = OperatorClass()
        println(operatorClass1 * operatorClass2)
    }
}"#, 1);
    typed_case!(does_report_when_suspending_iterator_is_used_67, "", r#"import kotlinx.coroutines.delay

class SuspendingIterator {
    suspend operator fun iterator(): Iterator<Any> = iterator { yield("value") }
}

suspend fun bar() {
    runCatching { 
        for (x in SuspendingIterator()) {
            println(x)
        }
    }
}"#, 1);
    typed_case!(does_report_when_nested_suspending_iterator_is_used_68, "", r#"import kotlinx.coroutines.delay

class SuspendingIterator {
    suspend operator fun iterator(): Iterator<String> = iterator { yield("value") }
}

suspend fun bar() {
    runCatching { 
        for (x in SuspendingIterator()) {
            for (y in SuspendingIterator()) {
                println(x + y)
            }
        }
    }
}"#, 1);
    typed_case!(does_report_when_nested_iterator_with_one_suspending_iterator_is_used_69, "", r#"import kotlinx.coroutines.delay

class SuspendingIterator {
    suspend operator fun iterator(): Iterator<Any> = iterator { yield("value") }
}

suspend fun bar() {
    runCatching { 
        for (x in 1..10) {
            for (y in SuspendingIterator()) {
                println(x.toString() + y)
            }
        }
    }
}"#, 1);
    typed_case!(does_report_when_suspending_iterator_is_used_withing_inlined_block_70, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class SuspendingIterator {
    suspend operator fun iterator(): Iterator<Any> = iterator { yield("value") }
}

inline fun foo(lambda: () -> Unit) {
    lambda()
}

suspend fun bar() {
    runCatching {
        foo {
            for (x in SuspendingIterator()) {
                println(x)
            }
        }
    }
}"#, 1);
    typed_case!(does_not_report_when_suspending_iterator_is_used_withing_non_inlined_block_71, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class SuspendingIterator {
    suspend operator fun iterator(): Iterator<Any> = iterator { yield("value") }
}

suspend fun bar() {
    runCatching { 
        MainScope().launch { 
            for (x in SuspendingIterator()) {
                println(x)
            }
        }
    }
}"#, 0);
    crate::typed_case_ignored!("the implicit invoke of a suspend function value resolves to the variable access in the semantic view", does_report_when_suspend_function_is_invoked_72, "", r#"import kotlinx.coroutines.delay

suspend fun foo() {
    val suspendBlock = suspend { }
    runCatching {
        suspendBlock()
    }
}"#, 1);
    typed_case!(does_not_report_when_suspend_block_is_passed_to_non_inline_function_73, "", r#"import kotlinx.coroutines.delay
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun bar(lambda: suspend () -> Unit) {
    MainScope().launch { lambda() }
}

suspend fun foo() {
    runCatching {
        bar {
            delay(1000L)
        }
    }
}"#, 0);
    typed_case!(does_not_report_when_using_ensureactive_approach_to_handle_cancellation_74_kotlin, "", r#"import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.CancellationException
import java.lang.Exception 

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: Exception) {
        if (e is CancellationException) currentCoroutineContext().ensureActive()
    }
}"#, 0);
    typed_case!(does_not_report_when_using_ensureactive_approach_to_handle_cancellation_74_java, "", r#"import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import java.util.concurrent.CancellationException
import java.lang.Exception 

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: Exception) {
        if (e is CancellationException) currentCoroutineContext().ensureActive()
    }
}"#, 0);
    typed_case!(report_when_using_checking_for_some_other_exception_type_75, "", r#"import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.CancellationException
import java.lang.Exception 
import java.io.IOException 

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: Exception) {
        if (e is IOException) currentCoroutineContext().ensureActive()
    }
}"#, 1);
    typed_case!(report_when_ensureactive_is_not_the_first_thing_inside_catch_76, "", r#"import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.CancellationException
import java.lang.Exception 

suspend fun performLongRunningWork() = delay(1_000_000_000L)

suspend fun foo() {
    try {
        delay(1000L)
    } catch (e: Exception) {
        performLongRunningWork()
        if (e is CancellationException) currentCoroutineContext().ensureActive()
    }
}"#, 1);
    typed_case!(reports_try_catch_in_explicit_suspend_lambda_initializer, "", r#"
        import kotlinx.coroutines.delay
        val operation: suspend () -> Unit = {
            try { delay(1) } catch (e: Exception) {}
        }
    "#, 1);

}

