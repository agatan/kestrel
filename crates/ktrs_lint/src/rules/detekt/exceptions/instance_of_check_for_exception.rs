//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/InstanceOfCheckForException.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(InstanceOfCheckForException, "InstanceOfCheckForException", "exceptions", "Instead of catching for a general exception type and checking for a specific exception type, use multiple catch blocks.", true, |ctx, sem, meta| {
    let t = ctx.tree;
    for &catch in ctx.nodes(CATCH) {
        let Some(param) = t.first_child_of_kind(catch, VALUE_PARAMETER_LIST).and_then(|l| t.first_child_of_kind(l, VALUE_PARAMETER)) else { continue };
        let Some(body) = t.first_child_of_kind(catch, BLOCK) else { continue };
        let param_name = t.name(param);
        let catch_type = t.type_reference(param).and_then(|r| sem.type_reference(r));
        for e in t.descendants(body).collect::<Vec<_>>() {
            let (left, right) = match t.kind(e) {
                IS_EXPRESSION => (t.children(e).find(|c| crate::psi::is_expression(t.kind(*c))), t.first_child_of_kind(e, TYPE_REFERENCE)),
                BINARY_WITH_TYPE if t.operation_token(e) == Some(AS_KEYWORD) => (t.binary_left(e), t.first_child_of_kind(e, TYPE_REFERENCE)),
                _ => continue,
            };
            let left_text = left.filter(|l| t.kind(*l) == REFERENCE_EXPRESSION).map(|l| t.node_text(l));
            if left_text.is_none() || left_text != param_name {
                continue;
            }
            let right_type = right.and_then(|r| sem.type_reference(r));
            let is_check = match (right_type, catch_type) {
                (Some(r), Some(c)) => {
                    // `kotlinx.coroutines.CancellationException` is a type alias of
                    // `java.util.concurrent.CancellationException`; checking for it is allowed.
                    let cancellation = sem.class_type("kotlinx.coroutines.CancellationException").is_some()
                        && r.fq_name().as_deref() == Some("java.util.concurrent.CancellationException");
                    r.is_subtype_of_type(c) && !cancellation
                }
                _ => true,
            };
            if is_check {
                ctx.report(e, meta.description);
            }
        }
    }
});

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/InstanceOfCheckForExceptionSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(has_is_and_as_checks, "", r#"fun x() {
    try {
    } catch(e: Exception) {
        if (e is IllegalArgumentException || (e as IllegalArgumentException) != null) {
            return
        }
    }
}"#, 2);
    typed_case!(has_nested_is_and_as_checks, "", r#"fun x() {
    try {
    } catch(e: Exception) {
        if (1 == 1) {
            val b = e !is IllegalArgumentException || (e as IllegalArgumentException) != null
        }
    }
}"#, 2);
    typed_case!(has_no_instance_of_check, "", r#"fun x() {
    try {
    } catch(e: Exception) {
        val s = ""
        if (s is String || (s as String) != null) {
            val other: Exception? = null
            val b = other !is IllegalArgumentException || (other as IllegalArgumentException) != null
        }
    }
}"#, 0);
    typed_case!(has_no_checks_for_the_subtype_of_an_exception, "", r#"interface I

fun foo() {
    try {
    } catch(e: Exception) {
        if (e is I || (e as I) != null) {
        }
    }
}"#, 0);
    typed_case!(checks_for_cancellation_exception, "", r#"import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive


suspend fun x() {
    try {
    } catch(e: Exception) {
        if (e is CancellationException) currentCoroutineContext().ensureActive()
    }
}"#, 0);

}
