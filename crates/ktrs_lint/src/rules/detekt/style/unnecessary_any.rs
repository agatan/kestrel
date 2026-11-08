//! Port of detekt UnnecessaryAny (detekt contributors, Apache-2.0), v2.0.0-alpha.6.
//! Modified: translated to Rust.
use crate::psi::Psi;
use crate::rules::detekt::typed_util::is_calling;
use ktrs_semantic::{Semantic, SymbolHandle};
use ktrs_syntax::{kind::SyntaxKind::*, NodeId, SyntaxTree};
const OMIT: &str = "`any {  }` expression can be omitted";
const CONTAINS: &str =
    "Use `contains` instead of `any {  }` call to check the presence of the element";
crate::simple_typed_rule!(
    UnnecessaryAny,
    "UnnecessaryAny",
    "style",
    "The `any {  }` usage is unnecessary.",
    false,
    |ctx, sem, _meta| {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if !is_calling(sem, call, &["kotlin.collections.any"]) {
                continue;
            }
            let args = t.value_arguments(call);
            let [arg] = args[..] else { continue };
            let Some(e) = t.argument_expression(arg) else {
                continue;
            };
            let function = match t.kind(e) {
                LAMBDA_EXPRESSION => t.function_literal(e),
                FUN => Some(e),
                _ => None,
            };
            let Some(f) = function else { continue };
            let Some(b) = t.body_expression(f) else {
                continue;
            };
            let ps = t.value_parameters(f);
            let mut parameters = Vec::new();
            let destructured = ps
                .first()
                .map(|p| {
                    t.descendants(*p)
                        .filter(|n| t.kind(*n) == DESTRUCTURING_DECLARATION_ENTRY)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !destructured.is_empty() {
                parameters.extend(
                    destructured
                        .iter()
                        .filter_map(|p| sem.declaration(*p).map(|s| s.handle)),
                );
            } else if let Some(&p) = ps.first() {
                parameters.extend(sem.declaration(p).map(|s| s.handle));
            } else if let Some(s) = sem.declaration(f) {
                parameters.extend(s.value_parameters().first().and_then(|p| p.symbol));
            }
            if parameters.is_empty() {
                continue;
            }
            let message = if t.kind(b) == BLOCK {
                let statements = t.block_statements(b);
                if statements.is_empty() {
                    None
                } else if count(t, sem, b, &parameters) == 0 {
                    Some(OMIT)
                } else if !destructured.is_empty() {
                    None
                } else {
                    let first = statements[0];
                    let s = if t.kind(first) == RETURN {
                        t.returned_expression(first)
                    } else {
                        Some(first)
                    };
                    s.and_then(|s| statement(t, sem, s, &parameters))
                }
            } else {
                statement(t, sem, b, &parameters)
            };
            if let Some(message) = message {
                ctx.report(call, message);
            }
        }
    }
);
fn count(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId, parameters: &[SymbolHandle]) -> usize {
    std::iter::once(e)
        .chain(t.descendants(e))
        .filter(|n| {
            t.kind(*n) == REFERENCE_EXPRESSION
                && sem
                    .reference(*n)
                    .is_some_and(|s| parameters.contains(&s.handle))
        })
        .count()
}
fn statement(
    t: &SyntaxTree,
    sem: Semantic<'_>,
    s: NodeId,
    parameters: &[SymbolHandle],
) -> Option<&'static str> {
    let pair = if t.kind(s) == BINARY_EXPRESSION && t.operation_token(s) == Some(EQEQ) {
        t.binary_left(s).zip(t.binary_right(s))
    } else if t.kind(s) == DOT_QUALIFIED_EXPRESSION {
        let selector = t.selector_expression(s)?;
        let call = sem.call(selector)?;
        let symbol = call.symbol();
        let ps = symbol.value_parameters();
        if symbol.info().name != "equals"
            || !symbol.return_type().is_some_and(|ty| ty.is_boolean())
            || ps.len() != 1
            || !sem.ty(ps[0].ty).is_any()
            || !sem.ty(ps[0].ty).is_marked_nullable()
        {
            return (count(t, sem, s, parameters) == 0).then_some(OMIT);
        }
        t.receiver_expression(s).zip(
            t.value_arguments(selector)
                .first()
                .and_then(|a| t.argument_expression(*a)),
        )
    } else {
        return (count(t, sem, s, parameters) == 0).then_some(OMIT);
    };
    let (mut left, mut right) = pair?;
    let mut lc = count(t, sem, left, parameters);
    let mut rc = count(t, sem, right, parameters);
    if lc > 0 && rc > 0 {
        return None;
    }
    if lc == 0 && rc == 0 {
        return Some(OMIT);
    }
    if rc == 1 {
        std::mem::swap(&mut left, &mut right);
        std::mem::swap(&mut lc, &mut rc);
    }
    if lc != 1 {
        return None;
    }
    // Only an expression with its own mainReference can be the lambda parameter.
    // The semantic call helper also accepts compound operator expressions.
    if t.kind(left) != REFERENCE_EXPRESSION { return None; }
    let it_ty = sem.reference(left)?.return_type()?;
    let value_ty = sem.call(right)?.symbol().return_type()?;
    value_ty.is_subtype_of_type(it_ty).then_some(CONTAINS)
}
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        reports_any_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it == value }
}"#,
        1
    );
    typed_case!(
        does_not_report_when_contains_is_used,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.contains(value)
}"#,
        0
    );
    typed_case!(
        does_not_report_when_any_is_used_with_multiline_lambda_body_to_find_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any {
        println(it)
        it == value
    }
}"#,
        0
    );
    typed_case!(
        reports_any_with_modified_value_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it == value * value }
}"#,
        1
    );
    typed_case!(
        does_not_report_any_with_modified_it_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it * it == value }
}"#,
        0
    );
    typed_case!(
        does_not_report_any_when_it_is_printed_with_chain,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it.also { println(it) } == value }
}"#,
        0
    );
    typed_case!(
        does_not_report_any_value_is_used_with_it,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it == it * value }
    list.any { it * value == it }
}"#,
        0
    );
    typed_case!(
        reports_any_with_explicit_return_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { return@any it == value }
}"#,
        1
    );
    typed_case!(
        reports_any_with_equals_call_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it.equals(value) }
}"#,
        1
    );
    typed_case!(
        reports_any_with_reverse_equals_call_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { value.equals(it) }
}"#,
        1
    );
    typed_case!(
        does_not_report_any_with_custom_equals_method_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Custom>, value: Custom) {
    list.any { it.equals(value) }
}
class Custom {
    fun equals(value: Custom) = false
}"#,
        0
    );
    typed_case!(
        does_not_report_any_with_safe_call_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int?>, value: Int?) {
    list.any { value?.equals(it) == true }
}"#,
        0
    );
    typed_case!(
        does_not_report_any_when_it_is_modified,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { value.equals(2 * it) }
}"#,
        0
    );
    typed_case!(
        does_report_any_when_it_is_not_used,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { value == 2 }
    list.any { 2 == value }
}"#,
        2
    );
    typed_case!(
        does_report_any_when_it_is_not_used_for_multiline_lambda,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { 
        println(value)
        value == 2
    }
}"#,
        1
    );
    typed_case!(
        does_not_report_any_when_one_of_destructed_value_of_it_is_used,
        "",
        r#"fun test(list: List<Pair<Int, Int>>, value: Int) {
    list.any { (a, b) ->
        value == b
    }

    list.any { (_, b) ->
        value == b
    }
}"#,
        0
    );
    typed_case!(
        does_report_any_when_none_of_destructed_value_of_it_is_used,
        "",
        r#"fun test(list: List<Pair<Int, Int>>, value: Int) {
    list.any { (a, b) ->
        false
    }

    list.any { (_, b) ->
        true
    }
}"#,
        2
    );
    typed_case!(
        does_report_any_when_it_is_not_used_in_presence_of_nested_it_with_different_value,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { value.also { println(it) } == 2 }
}"#,
        1
    );
    typed_case!(
        does_report_any_when_it_is_not_used_returns_boolean_directly,
        "",
        r#"fun test(list: List<Int>, value: Boolean) {
    list.any { true }
    list.any { value }
    list.any { value.also { println(it) } }
}"#,
        3
    );
    typed_case!(
        does_report_nested_violations,
        "",
        r#"fun test(list: List<Boolean>, values: List<Int>, value: Int) {
    list.any { it == values.any { it == value } }
}"#,
        2
    );
    typed_case!(
        does_report_nested_violations_with_named_it,
        "",
        r#"fun test(list: List<Boolean>, values: List<Int>, value: Int) {
    list.any { outerIt -> outerIt == values.any { it == value } }
}"#,
        2
    );
    typed_case!(
        does_report_any_when_value_is_modified,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it.equals(2 * value) }
}"#,
        1
    );
    typed_case!(
        reports_any_with_reverse_condition_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { value == it }
}"#,
        1
    );
    typed_case!(
        reports_any_with_multiline_binary_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, veryVeryVeryVeryVeryVeryVeryBigVariableName: Int) {
    list.any { 
        it == 
            veryVeryVeryVeryVeryVeryVeryBigVariableName 
    }
}"#,
        1
    );
    typed_case!(
        reports_any_with_explicit_lambda_signature_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any { it: Int -> it == value }
}"#,
        1
    );
    typed_case!(
        reports_any_with_name_argument_lambda_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any(predicate = { it == value })
}"#,
        1
    );
    typed_case!(reports_any_with_lambda_inside_parenthesis_signature_which_is_used_for_checking_presence_of_a_element, "", r#"fun test(list: List<Int>, value: Int) {
    list.any({ it == value })
}"#, 1);
    typed_case!(
        reports_any_with_anonymous_function_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any(fun(it: Int): Boolean {
        return it == value
    })
}"#,
        1
    );
    typed_case!(reports_any_with_anonymous_function_with_expression_body_which_is_used_for_checking_presence_of_a_element, "", r#"fun test(list: List<Int>, value: Int) {
    list.any(fun(it: Int) = it == value)
}"#, 1);
    typed_case!(
        reports_any_with_anonymous_function_with_expression_body_when_it_is_not_used,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any(fun(value: Int) = false)
}"#,
        1
    );
    typed_case!(
        does_not_report_any_with_no_parameter,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any()
}"#,
        0
    );
    typed_case!(
        does_not_report_any_having_extra_statement,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any {
        println(it)
        it == value
    }
}"#,
        0
    );
    typed_case!(
        does_not_report_any_having_not_eq_condition,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    list.any {
        it != value
    }
}"#,
        0
    );
    typed_case!(
        does_not_report_any_with_generic_param_where_value_is_not_generic,
        "",
        r#"fun <M>test(list: List<M>, value: Any) {
    list.any {
        it == value
    }
}"#,
        0
    );
    typed_case!(
        does_report_any_when_value_is_nonnull_subtype,
        "",
        r#"fun test(list: List<Int?>, value: Int) {
    list.any {
        it == value
    }
}"#,
        1
    );
    typed_case!(
        does_report_any_when_value_is_subtype,
        "",
        r#"fun test(list: List<Number>, value: Int) {
    list.any {
        it == value
    }
}"#,
        1
    );
    typed_case!(
        does_not_report_when_it_needs_to_operated_before_comparison,
        "",
        r#"fun test() {
    listOf(1F).any {
        it.toInt() == 2
    }
}"#,
        0
    );
    typed_case!(
        does_report_when_value_needs_to_operated_before_comparison,
        "",
        r#"fun test() {
    listOf(1).any {
        it == 2.0.toInt()
    }
}"#,
        1
    );
    typed_case!(
        does_not_report_any_with_predicate_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int) {
    val predicate = { it: Int -> it == value }
    list.any(predicate)
}"#,
        0
    );
    typed_case!(does_not_report_any_with_predicate_with_type_which_is_used_for_checking_presence_of_a_element, "", r#"fun test(list: List<Int>, value: Int) {
    val predicate: (Int) -> Boolean = { it == value }
    list.any(predicate)
}"#, 0);
    typed_case!(does_not_report_any_with_predicate_with_anonymous_fun_which_is_used_for_checking_presence_of_a_element, "", r#"fun test(list: List<Int>, value: Int) {
    val predicate: (Int) -> Boolean = fun(it: Int): Boolean {
        return it == value
    }
    list.any(predicate)
}"#, 0);
    typed_case!(does_not_report_any_with_predicate_with_parenthesis_which_is_used_for_checking_presence_of_a_element, "", r#"fun test(list: List<Int>, value: Int) {
    val predicate = ({ it: Int -> it == value })
    list.any(predicate)
}"#, 0);
    typed_case!(
        does_not_report_any_with_param_which_is_used_for_checking_presence_of_a_element,
        "",
        r#"fun test(list: List<Int>, value: Int, predicate: (Int) -> Boolean) {
    list.any(predicate)
}"#,
        0
    );
    typed_case!(does_not_report_any_with_param_with_default_which_is_used_for_checking_presence_of_a_element, "", r#"fun test(list: List<Int>, value: Int, predicate: (Int) -> Boolean = { it == value }) {
    list.any(predicate)
}"#, 0);
}
