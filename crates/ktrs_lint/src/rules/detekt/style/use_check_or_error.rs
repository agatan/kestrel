//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseCheckOrError.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseCheckOrError, "UseCheckOrError", "style", "Use check() or error() instead of throwing an IllegalStateException.", true, |ctx, sem, meta| {
    let t = ctx.tree;
    for &throw in ctx.nodes(THROW) {
        // `isOnlyExpressionInLambda`.
        let only_in_lambda = t.parent(throw).is_some_and(|p| t.kind(p) == BLOCK && t.block_statements(p).len() == 1 && t.parent(p).is_some_and(|f| t.kind(f) == FUNCTION_LITERAL));
        if only_in_lambda {
            continue;
        }
        if is_exception_of_type(t, throw, "IllegalStateException") && is_empty_or_single_string_argument(t, sem, &throw_arguments(t, throw)) {
            ctx.report(throw, meta.description);
        }
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseCheckOrErrorSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_messages, typed_starts};

    typed_starts!(reports_if_a_an_illegalstateexception_is_thrown, "", r#"fun x(a: Int) {
    println("something")
    if (a < 0) throw IllegalStateException()
}"#, [(3, 16)]);
    typed_starts!(reports_if_a_an_illegalstateexception_is_thrown_conditionally_in_a_block, "", r#"fun x(a: Int) {
    println("something")
    if (a < 0) {
        throw IllegalStateException()
    }
}"#, [(4, 9)]);
    typed_starts!(reports_if_a_an_illegalstateexception_is_thrown_with_an_error_message, "", r#"fun x(a: Int) {
    println("something")
    if (a < 0) throw IllegalStateException("More details")
}"#, [(3, 16)]);
    typed_starts!(reports_if_a_an_illegalstateexception_is_thrown_as_default_case_of_a_when_expression, "", r#"fun x(a: Int) =
    when (a) {
        1 -> println("something")
        else -> throw IllegalStateException()
    }"#, [(4, 17)]);
    typed_starts!(reports_if_an_illegalstateexception_is_thrown_by_its_fully_qualified_name, "", r#"fun x(a: Int) {
    println("something")
    if (a < 0) throw java.lang.IllegalStateException()
}"#, [(3, 16)]);
    typed_starts!(reports_if_an_illegalstateexception_is_thrown_by_its_fully_qualified_name_using_the_kotlin_type_alias, "", r#"fun x(a: Int) {
    println("something")
    if (a < 0) throw kotlin.IllegalStateException()
}"#, [(3, 16)]);
    typed_case!(does_not_report_if_any_other_kind_of_exception_is_thrown, "", r#"class SomeBusinessException: Exception()

fun x(a: Int) {
    println("something")
    if (a < 0) throw SomeBusinessException()
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_thrown_has_a_message_and_a_cause, "", r#"fun missing(cause: Exception): Nothing {
    if  (cause != null) {
        throw IllegalStateException("message", cause)
    }
    throw Exception()
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_thrown_as_the_only_action_in_a_block, "", r#"import kotlin.time.Duration

class A
fun unsafeRunTimed(infinite: Duration): A = A()
fun A.fold(function: () -> Nothing, value: Any) = A()
fun identity(value: Any) = value

fun unsafeRunSync(): A =
    unsafeRunTimed(Duration.INFINITE)
        .fold({ throw IllegalStateException("message") }, ::identity)"#, 0);
    typed_starts!(reports_an_issue_if_the_exception_thrown_as_the_only_action_in_a_function, "", r#"fun doThrow(): Nothing = throw IllegalStateException("message")"#, [(1, 26)]);
    typed_starts!(reports_an_issue_if_the_exception_thrown_as_the_only_action_in_a_function_block, "", r#"fun doThrow(): Nothing { throw IllegalStateException("message") }"#, [(1, 26)]);
    typed_case!(does_not_report_if_the_exception_thrown_has_a_non_string_argument, "", r#"fun test(throwable: Throwable) {
    when(throwable) {
        is NumberFormatException -> println("a")
        else -> throw IllegalStateException(throwable)
    }
}"#, 0);
    typed_case!(does_not_report_if_the_exception_thrown_has_a_string_literal_argument_and_a_non_string_argument, "", r#"fun test(throwable: Throwable) {
    when(throwable) {
        is NumberFormatException -> println("a")
        else -> throw IllegalStateException("b", throwable)
    }
}"#, 0);
    typed_case!(reports_if_the_exception_thrown_has_a_non_literal_string_argument, "", r#"fun test(throwable: Throwable) {
    when(throwable) {
        is NumberFormatException -> println("a")
        else -> throw IllegalStateException(throwable.toString())
    }
}"#, 1);
    typed_case!(reports_if_the_exception_thrown_has_a_string_literal_argument, "", r#"fun test(throwable: Throwable) {
    when(throwable) {
        is NumberFormatException -> println("a")
        else -> throw IllegalStateException("b")
    }
}"#, 1);

}
