//! Port of detekt-rules-coroutines/src/main/kotlin/dev/detekt/rules/coroutines/SuspendFunWithCoroutineScopeReceiver.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(SuspendFunWithCoroutineScopeReceiver, "SuspendFunWithCoroutineScopeReceiver", "coroutines", "The `suspend` modifier should not be used for functions that use a CoroutinesScope as receiver. You should use suspend functions without the receiver or use plain functions and use coroutineScope { } instead.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &f in ctx.nodes(FUN) {
        let Some(suspend) = t.modifier(f, SUSPEND_KEYWORD) else { continue };
        let is_scope = t.receiver_type_reference(f).and_then(|r| sem.type_reference(r)).is_some_and(|ty| ty.is_subtype_of("kotlinx.coroutines.CoroutineScope"));
        if is_scope {
            let n = t.node(suspend);
            ctx.report_range(f, n.start, n.end, "`suspend` function uses CoroutineScope as receiver.");
        }
    }
});

// Port of detekt-rules-coroutines/src/test/kotlin/dev/detekt/rules/coroutines/SuspendFunWithCoroutineScopeReceiverSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_when_top_level_suspend_function_has_explicit_coroutinescope_receiver_type, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay

suspend fun CoroutineScope.foo() {
    launch {
        delay(timeMillis = 1000)
    }
}"#, 1);
    typed_case!(reports_when_top_level_suspend_function_has_explicit_coroutinescope_receiver_type_and_star_import_used, "", r#"import kotlinx.coroutines.*

suspend fun CoroutineScope.foo() {
    launch {
        delay(timeMillis = 1000)
    }
}"#, 1);
    typed_case!(reports_when_top_level_suspend_function_has_explicit_fqn_coroutinescope_receiver_type, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.delay

suspend fun kotlinx.coroutines.CoroutineScope.foo() {
    launch {
        delay(timeMillis = 1000)
    }
}"#, 1);
    typed_case!(reports_when_suspend_function_has_a_receiver_which_inherits_from_coroutinescope, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay

interface TestScope: CoroutineScope

suspend fun TestScope.foo() {
    launch {
        delay(timeMillis = 1000)
    }
}"#, 1);
    typed_case!(no_reports_when_plain_function_has_a_coroutinescope_as_receiver, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay

fun CoroutineScope.foo() {
    launch {
        delay(timeMillis = 1000)
    }
}"#, 0);
    typed_case!(no_reports_when_suspend_function_has_no_receiver, "", r#"import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.seconds

suspend fun foo() = coroutineScope {
    launch {
        delay(timeMillis = 1000)
    }
}"#, 0);
    typed_case!(no_reports_when_suspend_function_has_long_as_receiver, "", r#"import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.coroutineScope

suspend fun Long.foo() = coroutineScope {
    launch {
        delay(timeMillis = this@foo)
    }
}"#, 0);
    typed_case!(should_ignore_the_issue_suppression, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay

@Suppress("SuspendFunWithCoroutineScopeReceiver")
suspend fun CoroutineScope.foo() {
    delay(timeMillis = 1000)
}"#, 0);
    typed_case!(reports_when_lambda_parameter_has_suspend_coroutinescope_receiver_type_and_its_lambda_too, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import kotlinx.coroutines.coroutineScope

suspend fun CoroutineScope.foo(action: suspend CoroutineScope.() -> Unit) {
    action()
}"#, 1);

}
