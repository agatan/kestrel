//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseRequire.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseRequire, "UseRequire", "style", "Use require() instead of throwing an IllegalArgumentException.", true, |ctx, sem, meta| {
    let t = ctx.tree;
    for &throw in ctx.nodes(THROW) {
        if !is_exception_of_type(t, throw, "IllegalArgumentException") {
            continue;
        }
        // `hasMoreExpressionsInBlock`.
        if t.parent(throw).is_some_and(|p| t.kind(p) == BLOCK && t.block_statements(p).len() > 1) {
            continue;
        }
        if is_enclosed_by_conditional_statement(t, throw) && is_empty_or_single_string_argument(t, sem, &throw_arguments(t, throw)) {
            ctx.report(throw, meta.description);
        }
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseRequireSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_messages, typed_starts};

    typed_starts!(reports_if_a_precondition_throws_an_illegalargumentexception, "", r#"fun x(a: Int) {
    if (a < 0) throw IllegalArgumentException()
    println("something")
}"#, [(2, 16)]);
    typed_starts!(reports_if_a_precondition_throws_an_illegalargumentexception_as_the_only_statement_in_block_expression, "", r#"fun x(a: Int) {
    if (a < 0) {
        throw IllegalArgumentException()
    }
    println("something")
}"#, [(3, 9)]);
    typed_starts!(reports_if_a_precondition_throws_an_illegalargumentexception_with_more_details, "", r#"fun x(a: Int) {
    if (a < 0) throw IllegalArgumentException("More details")
    println("something")
}"#, [(2, 16)]);
    typed_starts!(reports_if_a_precondition_throws_a_fully_qualified_illegalargumentexception, "", r#"fun x(a: Int) {
    if (a < 0) throw java.lang.IllegalArgumentException()
    println("something")
}"#, [(2, 16)]);
    typed_starts!(reports_if_a_precondition_throws_a_fully_qualified_illegalargumentexception_using_the_kotlin_type_alias, "", r#"fun x(a: Int) {
    if (a < 0) throw kotlin.IllegalArgumentException()
    println("something")
}"#, [(2, 16)]);
    typed_case!(does_not_report_if_a_precondition_throws_a_different_kind_of_exception, "", r#"class SomeBusinessException: Exception()
fun x(a: Int) {
    if (a < 0) throw SomeBusinessException()
    println("something")
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_thrown_has_a_message_and_a_cause, "", r#"fun x(a: Int, cause: Exception) {
    if (a < 0) {
        throw IllegalArgumentException("message", cause)
    }
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exceptions_in_thrown_with_more_than_one_statement_in_block_expression, "", r#"fun x(a: Int) {
    if (a < 0) {
        println("bang!")
        throw IllegalArgumentException()
    }
    println("something")
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_thrown_as_the_only_action_in_a_block, "", r#"fun throwingFunction(): () -> Any = { throw IllegalArgumentException("message") }"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_thrown_unconditionally, "", r#"fun doThrow(): Nothing = throw IllegalArgumentException("message")"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_thrown_unconditionally_in_a_function_block, "", r#"fun doThrow() { throw IllegalArgumentException("message") }"#, 0);
    typed_case!(does_not_report_if_the_exception_thrown_has_a_non_string_argument, "", r#"fun test(throwable: Throwable) {
    if (throwable !is NumberFormatException) throw IllegalArgumentException(throwable)
}"#, 0);
    typed_case!(does_not_report_if_the_exception_thrown_has_a_string_literal_argument_and_a_non_string_argument, "", r#"fun test(throwable: Throwable) {
    if (throwable !is NumberFormatException) throw IllegalArgumentException("a", throwable)
}"#, 0);
    typed_case!(reports_if_the_exception_thrown_has_a_non_literal_string_argument, "", r#"fun test(throwable: Throwable) {
    val s = ""
    if (throwable !is NumberFormatException) throw IllegalArgumentException(s)
}"#, 1);
    typed_case!(does_not_report_an_issue_if_the_exception_is_inside_a_when, "", r#"import java.util.LinkedList

fun whenOrThrow(item : List<*>) = when(item) {
    is ArrayList<*> -> 1
    is LinkedList<*> -> 2
    else -> throw IllegalArgumentException("Not supported List type")
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_is_after_a_block, "", r#"fun doSomethingOrThrow(test: Int): Int {
    var index = 0
    repeat(test){
        if (Math.random() == 1.0) {
            return it
        }
    }
    throw IllegalArgumentException("Test was too big")
}"#, 0);
    typed_case!(does_not_report_an_issue_if_the_exception_is_after_a_elvis_operator, "", r#"import java.util.LinkedList

fun tryToCastOrThrow(list: List<*>) : LinkedList<*> {
    val subclass = list as? LinkedList
        ?: throw IllegalArgumentException("List is not a LinkedList")
    return subclass
}"#, 0);

}
