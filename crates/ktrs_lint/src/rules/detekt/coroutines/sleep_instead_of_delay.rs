//! Port of detekt-rules-coroutines/src/main/kotlin/dev/detekt/rules/coroutines/SleepInsteadOfDelay.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

crate::simple_typed_rule!(SleepInsteadOfDelay, "SleepInsteadOfDelay", "coroutines", "Usage of `Thread.sleep()` in coroutines can potentially halt multiple coroutines at once.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    let mut nodes: Vec<NodeId> = ctx.nodes(CALL_EXPRESSION).iter().chain(ctx.nodes(CALLABLE_REFERENCE_EXPRESSION)).copied().collect();
    nodes.sort();
    for e in nodes {
        if is_thread_sleep(t, sem, e) && should_report(t, sem, e) {
            ctx.report(e, "This use of Thread.sleep() inside a suspend function should be replaced by delay().");
        }
    }
});

fn is_thread_sleep(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> bool {
    if t.kind(e) == CALLABLE_REFERENCE_EXPRESSION {
        // Only references passed as arguments (invoked by the callee).
        return t.parent(e).is_some_and(|p| matches!(t.kind(p), VALUE_ARGUMENT | LAMBDA_ARGUMENT)) && sem.call(e).is_some_and(|c| c.fq_name() == "java.lang.Thread.sleep");
    }
    let symbol = sem.call(e).filter(|c| c.kind() == ktrs_semantic::CallKind::Function).map(|c| c.symbol()).or_else(|| sem.reference(e));
    symbol.is_some_and(|s| s.fq_name() == "java.lang.Thread.sleep")
}

/// The parameter of the call an argument is passed to (`valueArgumentMapping`).
fn argument_parameter<'a>(t: &SyntaxTree, sem: Semantic<'a>, arg: NodeId) -> Option<(ktrs_semantic::Symbol<'a>, ktrs_semantic::ParameterInfo)> {
    let call = t.strict_parent_of_kinds(arg, &[CALL_EXPRESSION])?;
    let resolved = sem.call(call).filter(|c| c.kind() == ktrs_semantic::CallKind::Function)?;
    let expr = t.argument_expression(arg)?;
    let inner = t.deparenthesize(expr);
    let index = resolved.arguments().iter().find(|a| a.node == expr || a.node == inner)?.parameter;
    let symbol = resolved.symbol();
    let param = symbol.value_parameters().into_iter().nth(index as usize)?;
    Some((symbol, param))
}

/// `getNearestParentForSuspension`.
fn nearest_parent_for_suspension(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> Option<NodeId> {
    let mut p = t.parent(e);
    while let Some(x) = p {
        let found = match t.kind(x) {
            VALUE_ARGUMENT | LAMBDA_ARGUMENT => argument_parameter(t, sem, x).is_some_and(|(f, param)| {
                f.info().kind == ktrs_semantic::SymbolKind::Function && (!f.info().modifiers.is_inline || param.is_noinline || param.is_crossinline)
            }),
            FUN => true,
            // `getParentOfType<KtProperty>(strict = true, KtValueArgument::class.java)`.
            LAMBDA_EXPRESSION => {
                let mut q = t.parent(x);
                let mut found = false;
                while let Some(y) = q {
                    match t.kind(y) {
                        PROPERTY => {
                            found = true;
                            break;
                        }
                        VALUE_ARGUMENT | LAMBDA_ARGUMENT => break,
                        _ => q = t.parent(y),
                    }
                }
                found
            }
            _ => false,
        };
        if found {
            return Some(x);
        }
        p = t.parent(x);
    }
    None
}

fn should_report(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> bool {
    let Some(parent) = nearest_parent_for_suspension(t, sem, e) else { return false };
    match t.kind(parent) {
        VALUE_ARGUMENT | LAMBDA_ARGUMENT => argument_parameter(t, sem, parent).is_some_and(|(_, param)| sem.ty(param.ty).is_suspend_function_type()),
        FUN => sem.declaration(parent).is_some_and(|s| s.info().modifiers.is_suspend),
        LAMBDA_EXPRESSION => t
            .strict_parent_of_kinds(parent, &[PROPERTY])
            .and_then(|p| sem.declaration(p))
            .and_then(|s| s.return_type())
            .is_some_and(|ty| ty.is_suspend_function_type()),
        _ => false,
    }
}

// Port of detekt-rules-coroutines/src/test/kotlin/dev/detekt/rules/coroutines/SleepInsteadOfDelaySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(should_report_no_issue_for_delay_in_suspend_functions, "", r#"import kotlinx.coroutines.delay
suspend fun foo() {
    delay(1000L)
}"#, 0);
    typed_case!(should_report_overloaded_thread_sleep_in_suspend_functions, "", r#"suspend fun foo() {
    Thread.sleep(1000L, 1000)
}"#, 1);
    typed_case!(should_not_report_thread_sleep_called_in_non_suspending_block, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async

fun bar(lambda: () -> Unit) {
    lambda()
}
fun foo() {
    CoroutineScope(Dispatchers.IO).async {
        bar {
            Thread.sleep(1000L)
        }
    }
}"#, 0);
    typed_case!(should_not_report_thread_sleep_called_in_inline_fun_with_noinline_lambda, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

inline fun bar(noinline lambda: () -> Unit) {
    lambda()
}
fun foo() {
    CoroutineScope(Dispatchers.IO).launch {
        bar {
            Thread.sleep(1000L)
        }
    }
}"#, 0);
    typed_case!(should_not_report_thread_sleep_called_in_inline_fun_with_crossinline_lambda, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

inline fun bar(crossinline lambda: () -> Unit) {
    lambda()
}
fun foo() {
    CoroutineScope(Dispatchers.IO).launch {
        bar {
            Thread.sleep(1000L)
        }
    }
}"#, 0);
    typed_case!(should_not_report_thread_sleep_called_in_non_suspending_coroutine_block, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.async
import kotlinx.coroutines.delay

fun customAsync(lambda: CoroutineScope.() -> Unit) {
    MainScope().lambda()
}
fun foo() {
    customAsync {
        Thread.sleep(1000L)
    }
}"#, 0);
    typed_case!(should_report_thread_sleep_called_in_custom_function_inside_suspend_lambda, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun suspendBlock(lambda: suspend () -> Unit) {
    MainScope().launch { 
        lambda()
    }
}

fun test() {
    suspendBlock { 
        Thread.sleep(1000L)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_custom_function_inside_suspend_lambda_wth_type_in_braces, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun suspendBlock(lambda: (suspend () -> Unit)) {
    MainScope().launch { 
        lambda()
    }
}

fun test() {
    suspendBlock { 
        Thread.sleep(1000L)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_custom_function_inside_suspend_lambda_with_lambda_in_braces, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun suspendBlock(lambda: suspend () -> Unit) {
    MainScope().launch { 
        lambda()
    }
}

fun test() {
    suspendBlock({ 
        Thread.sleep(1000L)
    })
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_custom_function_inside_suspend_lambda_with_named_lambda, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun suspendBlock(lambda: suspend () -> Unit) {
    MainScope().launch { 
        lambda()
    }
}

fun test() {
    suspendBlock(lambda = { 
        Thread.sleep(1000L)
    })
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_custom_function_inside_suspend_lambda_with_named_lambda_with_braces, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun suspendBlock(lambda: suspend () -> Unit) {
    MainScope().launch { 
        lambda()
    }
}

fun test() {
    suspendBlock(lambda = ({ 
        Thread.sleep(1000L)
    }))
}"#, 1);
    typed_case_ignored!("resolver gap: a call passing `Thread::sleep` to a `suspend (Long) -> Unit` parameter (suspend conversion of a callable reference) does not resolve", should_report_thread_sleep_callable_ref_called_in_custom_function_inside_suspend_lambda, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

fun suspendBlock(lambda: (suspend (Long) -> Unit)) {
    MainScope().launch {
        lambda(1000)
    }
}

fun test1() {
    suspendBlock(lambda = Thread::sleep)
}"#, 1);
    typed_case!(should_not_report_delay_callable_ref_called_in_custom_function_inside_suspend_lambda, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

fun suspendBlock(lambda: (suspend (Long) -> Unit)) {
    MainScope().launch {
        lambda(1000)
    }
}

fun test1() {
    suspendBlock(lambda = ::delay)
}"#, 0);
    typed_case!(should_report_thread_sleep_called_in_custom_inline_function_inside_suspend_crossinline_lambda, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

inline fun suspendBlock(crossinline lambda: suspend () -> Unit) {
    MainScope().launch {
        lambda()
    }
}

fun test() {
    suspendBlock {
        Thread.sleep(1000L)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_custom_inline_function_inside_suspend_noinline_lambda, "", r#"import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

inline fun suspendBlock(noinline lambda: suspend () -> Unit) {
    MainScope().launch {
        lambda()
    }
}

fun test() {
    suspendBlock {
        Thread.sleep(1000L)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_inside_local_function_defined_inside_lambda, "", r#"fun normalBlock(lambda: () -> Unit) {
    lambda()
}

fun test() {
    normalBlock {
        suspend fun test() {
            Thread.sleep(1000L)
        }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_when_called_inside_withcontext, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch { 
        withContext(Dispatchers.IO) {
            Thread.sleep(1000L)
        }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_and_used_as_dot_qualified_expression, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch { 
        Thread.sleep(1000L).also { 
            println(it)
        }
    }
}"#, 1);
    typed_case!(should_not_report_thread_sleep_when_used_inside_map_as_callable_reference_variable, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Suppress("RedundantSuspendModifier")
suspend fun test() {
    GlobalScope.launch {
        listOf(1L, 2L, 3L).map {
            @Suppress("UNUSED_VARIABLE")
            val temp: (Long) -> Unit = Thread::sleep
        }
    }
}"#, 0);
    typed_case!(should_report_thread_sleep_callable_reference_is_used_as_value_parameter, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch {
        listOf(1L, 2L, 3L).map(Thread::sleep)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_library_inline_function, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch {
        listOf(1L, 2L, 3L).map {
            Thread.sleep(it)
        }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_in_nested_inline_function_inside_coroutine_scope_lambda, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch {
        listOf(emptyList<Long>()).map { delays ->
            delays.map {
                Thread.sleep(it)
            }
        }
    }
}"#, 1);
    typed_case!(should_not_report_thread_sleep_called_in_nested_inline_function_with_noinline_function_in_between, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.concurrent.thread
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch {
        listOf(emptyList<Long>()).map { delays ->
            thread {
                delays.map {
                    Thread.sleep(it)
                }
            }
        }
    }
}"#, 0);
    typed_case!(should_report_thread_sleep_called_in_when_called_inside_custom_inline_function, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

inline fun inlineFun(lambda: () -> Unit) = lambda()

suspend fun test() {
    inlineFun { Thread.sleep(1000L) }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_inside_suspend_local_fun_inside_non_suspend_lambda_variable, "", r#"fun test() {
    val localLambda: () -> Unit = {
        suspend fun test() {
            Thread.sleep(1000L)
        }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_inside_suspend_local_fun_inside_nested_non_suspend_lambda_variable, "", r#"val localLambda: () -> Unit = {
    val localLambda2: () -> Unit = {
        suspend fun test() {
            Thread.sleep(1000L)
        }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_only_once_when_called_inside_both_suspend_function_and_suspend_lambda_block, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch

suspend fun test() {
    GlobalScope.launch {
        Thread.sleep(1000)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_only_once_called_inside_nested_suspend_fun, "", r#"
suspend fun test() {
    suspend fun test2() {
        Thread.sleep(1000)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_only_once_when_called_inside_nested_suspend_lambda, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch

fun test() {
    GlobalScope.launch {
        GlobalScope.launch { 
            Thread.sleep(1000)
         }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_inside_when_block, "", r#"suspend fun test(bool: Boolean) {
    when(bool) {
        true -> {
            Thread.sleep(1000L)
        }
        false -> {
            Thread.sleep(1000L)
        }
    }
}"#, 2);
    typed_case!(should_report_thread_sleep_called_inside_when_subject_variable_assignment, "", r#"suspend fun test(bool: Boolean) {
    when(val a = Thread.sleep(1000L)) {
        a -> {
            /* no-op */
        }
        else -> {
            /* no-op */
        }
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_when_called_inside_for_block, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

suspend fun test() {
    val bool = false
    for (i in 1..2) {
        Thread.sleep(1000L)
    }
}"#, 1);
    typed_case!(t_6176_should_not_report_when_inlined_lambda_is_inside_non_suspending_function, "", r#"class OhBoy {
    private val lock = Object()

    fun get(a: Int, b: Int) {
        synchronized(lock) {
            Thread.sleep(500)
        }
    }
}"#, 0);
    typed_case!(should_not_report_when_inlined_lambda_is_is_non_suspending_inner_fun_with_outer_is_fun_suspend, "", r#"suspend fun test() {
    fun testInner() {
        synchronized(Unit) {
            Thread.sleep(1000)
        }
    }
}"#, 0);
    typed_case_ignored!("resolver gap: `suspend { ... }` is not resolved as a call of kotlin.suspend in the semantic model", should_report_thread_sleep_in_suspend_variable, "", r#"val foo = suspend {
    Thread.sleep(1000)
}"#, 1);
    typed_case!(should_report_thread_sleep_in_suspend_lambda, "", r#"val foo: suspend () -> Unit = {
    Thread.sleep(1000)
}"#, 1);
    typed_case!(should_report_thread_sleep_in_suspend_lambda_with_type_inside_braces, "", r#"val foo: (suspend () -> Unit) = {
    Thread.sleep(1000)
}"#, 1);
    typed_case!(should_report_thread_sleep_in_suspend_lambda_with_expression_inside_braces, "", r#"val foo: suspend () -> Unit = ({
    Thread.sleep(1000)
})"#, 1);
    typed_case!(should_report_thread_sleep_in_suspend_lambda_with_variable, "", r#"val foo: suspend (Int, Int) -> Unit = { bar1, bar2 ->
    Thread.sleep(1000)
}"#, 1);
    typed_case!(should_not_report_thread_sleep_in_non_suspending_lambda, "", r#"val foo: () -> Unit = {
    Thread.sleep(1000)
}"#, 0);
    typed_case!(should_not_report_thread_sleep_in_non_suspending_lambda_inside_suspend_fun, "", r#"suspend fun foo() {
    val bar: () -> Unit = {
        Thread.sleep(1000)
    }
}"#, 0);
    typed_case!(should_report_thread_sleep_in_suspend_lambda_inside_non_suspending_fun, "", r#"fun foo() {
    val bar: suspend () -> Unit = {
        Thread.sleep(1000)
    }
}"#, 1);
    typed_case!(should_report_thread_sleep_called_inside_variable_declaration_inside_globalscope_launch, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch

val t = GlobalScope.launch {
    Thread.sleep(1000L)
}"#, 1);
    typed_case!(should_report_thread_sleep_called_inside_suspend_lambda_variable, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch {
        val localLambda: suspend () -> Unit = {
            Thread.sleep(1000)
        }
    }
}"#, 1);
    typed_case!(should_not_report_thread_sleep_called_inside_non_suspend_lambda_variable, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch

suspend fun test() {
    GlobalScope.launch {
        val localLambda: () -> Unit = {
            Thread.sleep(1000)
        }
    }
}"#, 0);
    typed_case!(should_not_report_thread_sleep_when_used_a_callable_reference_variable, "", r#"import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

fun test() {
    GlobalScope.launch {
         val funRef: (Long) -> Unit = Thread::sleep
    }
}"#, 0);

}
