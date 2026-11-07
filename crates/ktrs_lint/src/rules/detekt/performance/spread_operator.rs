//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/SpreadOperator.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(SpreadOperator, "SpreadOperator", "performance", "In most cases using a spread operator causes a full copy of the array to be created before calling a method. This may result in a performance penalty.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    const ARRAY_CALLS: &[&str] = &[
        "kotlin.arrayOf", "kotlin.emptyArray", "kotlin.booleanArrayOf", "kotlin.charArrayOf", "kotlin.intArrayOf", "kotlin.byteArrayOf", "kotlin.shortArrayOf",
        "kotlin.floatArrayOf", "kotlin.longArrayOf", "kotlin.doubleArrayOf", "kotlin.ubyteArrayOf", "kotlin.ushortArrayOf", "kotlin.uintArrayOf", "kotlin.ulongArrayOf",
        "kotlin.arrayOfNulls",
    ];
    for &list in ctx.nodes(VALUE_ARGUMENT_LIST) {
        for arg in t.children(list).filter(|c| t.kind(*c) == VALUE_ARGUMENT).collect::<Vec<_>>() {
            if !t.children(arg).any(|c| t.kind(c) == MUL) {
                continue;
            }
            // `canSkipArrayCopyForSpreadArgument`.
            let can_skip = t.argument_expression(arg).and_then(|e| sem.call(e)).is_some_and(|call| {
                let info = call.symbol().info();
                match call.kind() {
                    ktrs_semantic::CallKind::VariableAccess => info.kind == ktrs_semantic::SymbolKind::ValueParameter && info.modifiers.is_vararg,
                    ktrs_semantic::CallKind::Function => info.kind == ktrs_semantic::SymbolKind::Constructor || ARRAY_CALLS.contains(&info.fq_name.as_str()),
                    ktrs_semantic::CallKind::CallableReference => false,
                }
            });
            if !can_skip {
                ctx.report(list, "Used in this way a spread operator causes a full copy of the array to be created before calling a method. This may result in a performance penalty.");
            }
        }
    }
});

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/SpreadOperatorSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_when_array_copy_required_using_named_parameters, "", r#"val xsArray = intArrayOf(1)
fun foo(vararg xs: Int) {}
val testVal = foo(xs = *xsArray)"#, 1);
    typed_case!(reports_when_array_copy_required_without_using_named_parameters, "", r#"val xsArray = intArrayOf(1)
fun foo(vararg xs: Int) {}
val testVal = foo(*xsArray)"#, 1);
    typed_case!(doesn_t_report_when_using_array_constructor_with_spread_operator, "", r#"fun foo(vararg xs: Int) {}
val testVal = foo(xs = *intArrayOf(1))"#, 0);
    typed_case!(doesn_t_report_when_using_array_constructor_with_spread_operator_when_varargs_parameter_comes_first, "", r#"fun <T> asList(vararg ts: T, stringValue: String): List<Int> = listOf(1,2,3)
val list = asList(-1, 0, *arrayOf(1, 2, 3), 4, stringValue = "5")"#, 0);
    typed_case!(doesn_t_report_when_passing_values_directly, "", r#"fun <T> asList(vararg ts: T, stringValue: String): List<Int> = listOf(1,2,3)
val list = asList(-1, 0, 1, 2, 3, 4, stringValue = "5")"#, 0);
    typed_case!(doesn_t_report_when_function_doesn_t_take_a_vararg_parameter, "", r#"fun test0(strs: Array<String>) {
    test(strs)
}

fun test(strs: Array<String>) {
    strs.forEach { println(it) }
}"#, 0);
    typed_case!(doesn_t_report_with_expression_inside_params, "", r#"fun test0(strs: Array<String>) {
    test(2*2)
}

fun test(test : Int) {
    println(test)
}"#, 0);
    typed_case!(respects_pass_through_of_vararg_parameter_3145, "", r#"fun b(vararg bla: Int) = Unit
fun a(vararg bla: Int) {
    b(*bla)
}"#, 0);
    typed_case!(reports_shadowed_vararg_declaration_which_may_lead_to_array_copy_3145, "", r#"fun b(vararg bla: String) = Unit

fun a(vararg bla: Int) {
    val bla = arrayOf("")
    b(*bla)
}"#, 1);

}
