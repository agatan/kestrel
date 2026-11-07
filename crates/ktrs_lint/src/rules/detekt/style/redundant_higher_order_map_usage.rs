//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/RedundantHigherOrderMapUsage.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

crate::simple_typed_rule!(RedundantHigherOrderMapUsage, "RedundantHigherOrderMapUsage", "style", "Checks for redundant 'map' calls, which can be removed.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(callee) = t.callee_expression(call).filter(|c| t.node_text(*c) == "map") else { continue };
        let Some(lambda) = map_lambda(t, call) else { continue };
        let Some(function_literal) = t.function_literal(lambda) else { continue };
        let Some(body) = t.first_child_of_kind(function_literal, BLOCK) else { continue };
        let statements = t.block_statements(body);
        let Some(resolved) = sem.call(call).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) else { continue };
        if !matches!(resolved.fq_name().as_str(), "kotlin.collections.map" | "kotlin.sequences.map") {
            continue;
        }
        let Some(receiver) = resolved.dispatch_receiver().or_else(|| resolved.extension_receiver()) else { continue };
        let is_list = receiver.is_subtype_of("kotlin.collections.List");
        let is_set = receiver.is_subtype_of("kotlin.collections.Set");
        let is_sequence = receiver.is_subtype_of("kotlin.sequences.Sequence");
        if !is_list && !is_set && !is_sequence {
            continue;
        }
        if !is_redundant(t, sem, lambda, function_literal, &statements) {
            continue;
        }
        let message = if statements.len() != 1 {
            "This 'map' call can be replaced with 'onEach' or 'forEach'."
        } else if is_set {
            "This 'map' call can be replaced with 'toList'."
        } else {
            "This 'map' call can be removed."
        };
        ctx.report(callee, message);
    }
});

/// `KtCallExpression.lambda()`: the single (lambda) argument, unless its parameter destructures.
fn map_lambda(t: &SyntaxTree, call: NodeId) -> Option<NodeId> {
    let lambdas = t.lambda_arguments(call);
    let argument = match lambdas[..] {
        [l] => l,
        _ => match t.value_arguments(call)[..] {
            [a] => a,
            _ => return None,
        },
    };
    let mut e = t.argument_expression(argument)?;
    while matches!(t.kind(e), LABELED_EXPRESSION | ANNOTATED_EXPRESSION) {
        e = t.children(e).filter(|c| crate::psi::is_expression(t.kind(*c))).last()?;
    }
    if t.kind(e) != LAMBDA_EXPRESSION {
        return None;
    }
    let first = t.function_literal(e).map(|f| t.value_parameters(f)).and_then(|p| p.first().copied());
    if first.is_some_and(|p| t.first_child_of_kind(p, DESTRUCTURING_DECLARATION).is_some()) {
        return None;
    }
    Some(e)
}

fn is_reference_to(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId, parameter: ktrs_semantic::SymbolHandle) -> bool {
    let name = if t.kind(e) == RETURN { t.returned_expression(e) } else { Some(e) };
    name.filter(|n| t.kind(*n) == REFERENCE_EXPRESSION).and_then(|n| sem.reference(n)).is_some_and(|s| s.handle == parameter)
}

fn is_redundant(t: &SyntaxTree, sem: Semantic<'_>, lambda: NodeId, function_literal: NodeId, statements: &[NodeId]) -> bool {
    let Some(params) = sem.declaration(function_literal).map(|s| s.value_parameters()) else { return false };
    let [param] = &params[..] else { return false };
    let Some(parameter) = param.symbol else { return false };
    let Some(&last) = statements.last() else { return false };
    if !is_reference_to(t, sem, last, parameter) {
        return false;
    }
    t.descendants(function_literal)
        .filter(|d| t.kind(*d) == RETURN && *d != last && label_targets_lambda(t, *d, lambda))
        .all(|r| is_reference_to(t, sem, r, parameter))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/RedundantHigherOrderMapUsageSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(lambda_body_is_not_single_statement, "", r#"fun doSomething() {}

fun test() {
    listOf(1, 2, 3)
        .map {
            doSomething()
            it
        }
        .filter { it > 1 }
}"#, ["This 'map' call can be replaced with 'onEach' or 'forEach'."]);
    typed_case!(explicit_lambda_parameter, "", r#"fun test() {
    listOf(1, 2, 3).map { foo -> foo }
}"#, 1);
    typed_case!(lambda_in_argument_list, "", r#"fun test() {
    listOf(1).map({ it })
}"#, 1);
    typed_case!(labeled_return, "", r#"fun test(list: List<Int>) {
    list.map {
        if (it == 1) return@map it
        if (it == 2) return@map it
        it
    }
}"#, 1);
    typed_case!(return_for_outer_function, "", r#"fun doSomething() {}

fun test(list: List<Int>): List<Int> {
    return list.map {
        if (it == 1) return emptyList()
        doSomething()
        it
    }
}"#, 1);
    typed_case!(return_for_outer_lambda, "", r#"fun test(list: List<Int>): List<String> {
    return listOf("a", "b", "c").map outer@{ s ->
        list.map {
            if (it == 1) return@outer "-"
            it
        }.joinToString("") + s
    }
}"#, 1);
    typed_case!(implicit_receiver, "", r#"fun List<Int>.test() {
    map { it }
}"#, 1);
    typed_case!(this_receiver, "", r#"fun List<Int>.test() {
    this.map { it }
}"#, 1);
    typed_case!(mutable_list_receiver, "", r#"fun test() {
    mutableListOf(1).map { it }
}"#, 1);
    typed_case!(sequence_receiver, "", r#"fun test() {
    val x:Sequence<Int> = sequenceOf(1).map { it }
}"#, 1);
    typed_messages!(set_receiver, "", r#"fun test() {
    setOf(1).map { it }
}"#, ["This 'map' call can be replaced with 'toList'."]);
    typed_case!(last_statement_is_not_lambda_parameter, "", r#"fun test() {
    listOf(1, 2, 3)
        .filter { it > 1 }
        .map { it + 1 }
}"#, 0);
    typed_case!(labeled_return_is_not_lambda_parameter, "", r#"fun test(list: List<Int>) {
    list.map {
        if (it == 1) return@map 0
        it
    }
}"#, 0);
    typed_case!(destructuring_lambda_parameter, "", r#"fun test() {
    listOf(1 to 2).map { (a, b) -> a }
}"#, 0);
    typed_case!(map_receiver, "", r#"fun test() {
    val x: List<Map.Entry<Int, String>> = mapOf(1 to "a").map { it }
}"#, 0);

}
