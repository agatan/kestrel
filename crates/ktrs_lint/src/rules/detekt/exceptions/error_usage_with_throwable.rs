//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ErrorUsageWithThrowable.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(ErrorUsageWithThrowable, "ErrorUsageWithThrowable", "exceptions", "Passing `Throwable` in `error` method is ambiguous. Use `error(throwable.message ?: \"No error message provided\")` instead.", false, |ctx, sem, meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        if !is_calling(sem, call, &["kotlin.error"]) {
            continue;
        }
        let Some(argument) = t.value_arguments(call).first().and_then(|a| t.argument_expression(*a)) else { continue };
        let throwable = sem.expression_type(argument).is_some_and(|ty| ty.is_subtype_of("kotlin.Throwable") || ty.is_subtype_of("java.lang.Throwable"));
        if throwable {
            ctx.report(argument, meta.description);
        }
    }
});

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ErrorUsageWithThrowableSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_starts!(reports_error_getting_called_with_exception_instance, "", r#"fun foo() {
    try {
        // ... some code
    } catch(err: RuntimeException) {
        // some addition handling
        error(err)
    }
}"#, [(6, 15)]);
    typed_case!(does_not_report_error_getting_called_with_exception_message, "", r#"fun foo() {
    try {
        // ... some code
    } catch(err: RuntimeException) {
        // some addition handling
        error(err.message.orEmpty())
    }
}"#, 0);
    typed_case!(does_not_report_error_getting_called_with_exception_stacktrace, "", r#"fun foo() {
    try {
        // ... some code
    } catch(exception: RuntimeException) {
        // some addition handling
        error(exception.stackTraceToString())
    }
}"#, 0);
    typed_case!(does_not_report_for_custom_error_fun_getting_called_with_error_instance, "", r#"fun error(any: Any) = println("error called with $any")

fun foo() {
    try {
        // ... some code
    } catch(e: RuntimeException) {
        // some addition handling
        error(e)
    }
}"#, 0);
    typed_case!(does_report_with_java_throwable_types, "", r#"import java.lang.System

fun foo() {
    val illegalStateExceptionJava = java.lang.IllegalStateException("")
    val throwableJava = java.lang.Throwable("")
    when(System.currentTimeMillis() % 4) {
        0L -> error(illegalStateExceptionJava)
        1L -> error(throwableJava)
    }
}"#, 2);
    typed_case!(does_report_with_kotlin_throwable_types, "", r#"import java.lang.System

fun foo() {
    val illegalStateExceptionJava = kotlin.IllegalStateException("")
    val throwableJava = kotlin.Throwable("")
    when(System.currentTimeMillis() % 4) {
        0L -> error(illegalStateExceptionJava)
        1L -> error(throwableJava)
    }
}"#, 2);
}
