//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UselessCallOnNotNull.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UselessCallOnNotNull, "UselessCallOnNotNull", "style", "This call on a non-null reference may be reduced or removed. Some calls are intended to be called on nullable collection or text types (e.g. `String?`).When this call is used on a reference to a non-null type (e.g. `String`) it is redundant and will have no effect, so it can be removed.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    const USELESS: &[(&str, Option<&str>)] = &[
        ("kotlin.collections.orEmpty", None),
        ("kotlin.sequences.orEmpty", None),
        ("kotlin.text.orEmpty", None),
        ("kotlin.text.isNullOrEmpty", Some("isEmpty")),
        ("kotlin.text.isNullOrBlank", Some("isBlank")),
        ("kotlin.collections.isNullOrEmpty", Some("isEmpty")),
    ];
    const OF_NOT_NULL: &[(&str, &str)] = &[("kotlin.collections.listOfNotNull", "listOf"), ("kotlin.collections.setOfNotNull", "setOf")];
    for &e in ctx.nodes(DOT_QUALIFIED_EXPRESSION).iter().chain(ctx.nodes(SAFE_ACCESS_EXPRESSION)) {
        let callee = t.selector_expression(e).and_then(|s| if t.kind(s) == CALL_EXPRESSION { t.callee_expression(s) } else { Some(s) });
        let Some(callee_text) = callee.map(|c| t.node_text(c)) else { continue };
        if !matches!(callee_text, "orEmpty" | "isNullOrEmpty" | "isNullOrBlank") {
            continue;
        }
        if t.receiver_expression(e).and_then(|r| sem.expression_type(r)).is_some_and(|ty| ty.can_be_null()) {
            continue;
        }
        let Some(call) = sem.call(e).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) else { continue };
        let fq = call.fq_name();
        let Some((_, replacement)) = USELESS.iter().find(|(n, _)| *n == fq) else { continue };
        let message = match replacement {
            Some(r) => format!("Replace {callee_text} with {r}"),
            None => format!("Remove redundant call to {callee_text}"),
        };
        ctx.report(e, message);
    }
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(callee_text) = t.callee_expression(call).map(|c| t.node_text(c)) else { continue };
        if !matches!(callee_text, "listOfNotNull" | "setOfNotNull") {
            continue;
        }
        let fq = sem.call(call).filter(|c| c.kind() == ktrs_semantic::CallKind::Function).map(|c| c.fq_name());
        let Some((_, replacement)) = OF_NOT_NULL.iter().find(|(n, _)| Some(*n) == fq.as_deref()) else { continue };
        let has_nullable_type = t.value_arguments(call).iter().any(|a| {
            let Some(e) = t.argument_expression(*a) else { return false };
            let ty = sem.expression_type(e);
            let is_spread = t.children(*a).any(|c| t.kind(c) == MUL);
            let ty = if is_spread { ty.and_then(|ty| ty.argument(0)) } else { ty };
            ty.is_some_and(|ty| ty.can_be_null())
        });
        if !has_nullable_type {
            ctx.report(call, format!("Replace {callee_text} with {replacement}"));
        }
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UselessCallOnNotNullSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(reports_when_calling_orempty_on_a_list, "", r#"val testList = listOf("string").orEmpty()"#, ["Remove redundant call to orEmpty"]);
    typed_messages!(reports_when_calling_orempty_on_a_list_with_a_safe_call, "", r#"val testList = listOf("string")?.orEmpty()"#, ["Remove redundant call to orEmpty"]);
    typed_messages!(reports_when_calling_orempty_on_a_list_in_a_chain, "", r#"val testList = listOf("string").orEmpty().map { }"#, ["Remove redundant call to orEmpty"]);
    typed_messages!(reports_when_calling_orempty_on_a_list_with_a_platform_type, "", r#"val testSequence = System.getenv().keys.toList().orEmpty()"#, ["Remove redundant call to orEmpty"]);
    typed_case!(does_not_report_when_calling_orempty_on_a_nullable_list, "", r#"val testList: List<String>? = listOf("string")
val nonNullableTestList = testList.orEmpty()"#, 0);
    typed_messages!(reports_when_calling_isnullorblank_on_a_string_with_a_safe_call, "", r#"val testString = ""?.isNullOrBlank()"#, ["Replace isNullOrBlank with isBlank"]);
    typed_case!(does_not_report_when_calling_isnullorblank_on_a_nullable_string, "", r#"val testString: String? = ""
val nonNullableTestString = testString.isNullOrBlank()"#, 0);
    typed_messages!(reports_when_calling_isnullorempty_on_a_string, "", r#"val testString = "".isNullOrEmpty()"#, ["Replace isNullOrEmpty with isEmpty"]);
    typed_case!(reports_when_calling_isnullorempty_on_a_string_with_a_safe_call, "", r#"val testString = ""?.isNullOrEmpty()"#, 1);
    typed_case!(does_not_report_when_calling_isnullorempty_on_a_nullable_string, "", r#"val testString: String? = ""
val nonNullableTestString = testString.isNullOrEmpty()"#, 0);
    typed_messages!(reports_when_calling_orempty_on_a_string, "", r#"val testString = "".orEmpty()"#, ["Remove redundant call to orEmpty"]);
    typed_case!(does_not_report_when_calling_orempty_on_a_nullable_string, "", r#"val testString: String? = ""
val nonNullableTestString = testString.orEmpty()"#, 0);
    typed_messages!(reports_when_calling_orempty_on_a_sequence, "", r#"val testSequence = listOf(1).asSequence().orEmpty()"#, ["Remove redundant call to orEmpty"]);
    typed_case!(does_not_report_when_calling_orempty_on_a_nullable_sequence, "", r#"val testSequence: Sequence<Int>? = listOf(1).asSequence()
val nonNullableTestSequence = testSequence.orEmpty()"#, 0);
    typed_messages!(only_reports_on_a_kotlin_list, "", r#"fun String.orEmpty(): List<Char> = this.toCharArray().asList()

val noList = "str".orEmpty()
val list = listOf(1, 2, 3).orEmpty()"#, ["Remove redundant call to orEmpty"]);
    typed_messages!(reports_when_calling_listofnotnull_on_all_non_nullable_arguments, "", r#"val strings = listOfNotNull("string")"#, ["Replace listOfNotNull with listOf"]);
    typed_messages!(reports_when_calling_listofnotnull_with_no_arguments, "", r#"val strings = listOfNotNull<String>()"#, ["Replace listOfNotNull with listOf"]);
    typed_case!(does_not_report_when_calling_listofnotnull_on_at_least_one_nullable_argument, "", r#"val strings = listOfNotNull("string", null)"#, 0);
    typed_case!(does_not_report_when_calling_listofnotnull_with_spread_operator, "", r#"val nullableArray = arrayOf("string", null)
val strings = listOfNotNull(*nullableArray)"#, 0);
    typed_messages!(reports_when_calling_listofnotnull_with_spread_operator_on_all_non_nullable_arguments, "", r#"val nonNullableArray = arrayOf("string", "bar")
val strings = listOfNotNull(*nonNullableArray)"#, ["Replace listOfNotNull with listOf"]);
    typed_case!(does_not_report_when_calling_listofnotnull_with_a_mix_of_null_spread_and_non_null_non_spread, "", r#"val nullableArray = arrayOf("string", null)
val nonNullableArray = arrayOf("string", "bar")
val strings = listOfNotNull("string", *nonNullableArray, "foo", *nullableArray)"#, 0);
    typed_case!(does_not_report_when_calling_listofnotnull_with_a_mix_of_non_null_spread_and_null_non_spread, "", r#"val nonNullableArray = arrayOf("string", "bar")
val strings = listOfNotNull("string", *nonNullableArray, null)"#, 0);
    typed_messages!(reports_when_calling_listofnotnull_with_a_mix_of_spread_and_non_spread_all_non_null, "", r#"val nonNullableArray = arrayOf("string", "bar")
val otherNonNullableArray = arrayOf("foobar")
val strings = listOfNotNull("string", *nonNullableArray, "foo", *otherNonNullableArray)"#, ["Replace listOfNotNull with listOf"]);
    typed_case!(does_not_report_when_calling_custom_function_named_listofnotnull_on_all_non_nullable_arguments, "", r#"fun <T : Any> listOfNotNull(vararg elements: T?): List<T> = TODO()

val strings = listOfNotNull("string", null)"#, 0);
    typed_case!(does_not_report_when_calling_listofnotnull_with_values_whose_type_is_unknown, "", r#"fun test() {
    listOfNotNull(unknown)
}"#, 0);
    typed_case!(does_not_report_when_calling_listofnotnull_with_values_whose_type_is_derived_and_unknown, "", r#"import kotlin.random.Random

fun test() {
    listOfNotNull(unknown.takeIf { Random.nextBoolean() })
}"#, 0);
    typed_messages!(reports_when_calling_isnullorempty_on_a_list, "", r#"fun test(list: List<Int>) {
    list.isNullOrEmpty()
}"#, ["Replace isNullOrEmpty with isEmpty"]);
    typed_messages!(reports_when_calling_setofnotnull_on_all_non_nullable_arguments, "", r#"val strings = setOfNotNull("string")"#, ["Replace setOfNotNull with setOf"]);
    typed_case!(does_not_report_when_calling_isnullorblank_on_flexible_string, "", r#"val flexibleString = System.getProperty("propertyName")
val isFlexibleStringNullOrBlank = flexibleString.isNullOrBlank()"#, 0);

}
