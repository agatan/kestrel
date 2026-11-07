//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnnecessaryFilter.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

crate::simple_typed_rule!(UnnecessaryFilter, "UnnecessaryFilter", "style", "`filter()` with other collection operations may be simplified.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        if matching_call(t, sem, call, FILTER).is_none() {
            continue;
        }
        // `lambdaArguments.singleOrNull() ?: valueArguments.singleOrNull()`.
        let lambdas = t.lambda_arguments(call);
        let argument = match lambdas[..] {
            [l] => Some(l),
            _ => match t.value_arguments(call)[..] {
                [a] => Some(a),
                _ => None,
            },
        };
        let Some(lambda) = argument.and_then(|a| t.argument_expression(a)).and_then(|e| unpack_function_literal(t, e)) else { continue };
        let lambda_text = t.node_text(lambda);
        let qualified_or_call = qualified_for_selector_or_this(t, call);
        let Some(next) = next_call(t, sem, qualified_or_call) else { continue };
        if t.kind(next) == CALL_EXPRESSION && !t.value_arguments(next).is_empty() {
            continue;
        }
        if let Some(i) = matching_call(t, sem, next, &SECOND_CALLS.iter().map(|s| s.0).collect::<Vec<_>>()) {
            let operator = SECOND_CALLS.iter().find(|s| s.0 == i).map(|s| s.1).unwrap_or("");
            let text = t.node_text(call);
            ctx.report(call, format!("'{text}' can be replaced by '{operator} {lambda_text}'"));
        }
    }
});

const FILTER: &[&str] = &["kotlin.collections.filter", "kotlin.sequences.filter", "kotlin.text.filter"];

/// (FQ name of the second call, the operator replacing `filter` + it).
const SECOND_CALLS: &[(&str, &str)] = &[
    ("kotlin.collections.List.size", "count"),
    ("kotlin.collections.List.isEmpty", "none"),
    ("kotlin.collections.isNotEmpty", "any"),
    ("kotlin.collections.count", "count"),
    ("kotlin.collections.any", "any"),
    ("kotlin.collections.none", "none"),
    ("kotlin.collections.first", "first"),
    ("kotlin.collections.firstOrNull", "firstOrNull"),
    ("kotlin.collections.last", "last"),
    ("kotlin.collections.lastOrNull", "lastOrNull"),
    ("kotlin.collections.single", "single"),
    ("kotlin.collections.singleOrNull", "singleOrNull"),
    ("kotlin.sequences.count", "count"),
    ("kotlin.sequences.any", "any"),
    ("kotlin.sequences.none", "none"),
    ("kotlin.sequences.first", "first"),
    ("kotlin.sequences.firstOrNull", "firstOrNull"),
    ("kotlin.sequences.last", "last"),
    ("kotlin.sequences.lastOrNull", "lastOrNull"),
    ("kotlin.sequences.single", "single"),
    ("kotlin.sequences.singleOrNull", "singleOrNull"),
    ("kotlin.text.isEmpty", "none"),
    ("kotlin.text.isNotEmpty", "any"),
    ("kotlin.text.count", "count"),
    ("kotlin.text.any", "any"),
    ("kotlin.text.none", "none"),
    ("kotlin.text.first", "first"),
    ("kotlin.text.firstOrNull", "firstOrNull"),
    ("kotlin.text.last", "last"),
    ("kotlin.text.lastOrNull", "lastOrNull"),
    ("kotlin.text.single", "single"),
    ("kotlin.text.singleOrNull", "singleOrNull"),
];

/// `getCalleeExpressionIfAny()`.
fn callee_expression_if_any(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    match t.kind(e) {
        CALL_EXPRESSION => t.callee_expression(e),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => t.selector_expression(e).and_then(|s| callee_expression_if_any(t, s)),
        REFERENCE_EXPRESSION => Some(e),
        _ => None,
    }
}

/// `matchingCall(fqNames)`: the FQ name of the resolved callee if it is one of `fq_names`.
fn matching_call(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId, fq_names: &[&'static str]) -> Option<&'static str> {
    let callee = t.node_text(callee_expression_if_any(t, e)?);
    if !fq_names.iter().any(|f| f.rsplit('.').next() == Some(callee)) {
        return None;
    }
    let fq = sem.call(e).map(|c| c.fq_name()).or_else(|| sem.reference(e).map(|s| s.fq_name()))?;
    fq_names.iter().copied().find(|f| *f == fq)
}

/// `unpackFunctionLiteral()`: the lambda, looking through labels and annotations.
fn unpack_function_literal(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    match t.kind(e) {
        LAMBDA_EXPRESSION => Some(e),
        LABELED_EXPRESSION | ANNOTATED_EXPRESSION => t.children(e).filter(|c| crate::psi::is_expression(t.kind(*c))).last().and_then(|x| unpack_function_literal(t, x)),
        _ => None,
    }
}

/// `getQualifiedExpressionForSelectorOrThis()`.
fn qualified_for_selector_or_this(t: &SyntaxTree, e: NodeId) -> NodeId {
    match t.parent(e).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.selector_expression(*p) == Some(e)) {
        Some(p) => p,
        None => e,
    }
}

/// `getQualifiedExpressionForReceiver()`.
fn qualified_for_receiver(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    t.parent(e).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.receiver_expression(*p) == Some(e))
}

fn parent_property(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    t.parent(e).filter(|p| t.kind(*p) == PROPERTY && t.initializer(*p) == Some(e))
}

fn parent_return(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    t.parent(e).filter(|p| t.kind(*p) == RETURN && t.returned_expression(*p) == Some(e))
}

fn next_call(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> Option<NodeId> {
    if let Some(s) = qualified_for_receiver(t, e).and_then(|q| t.selector_expression(q)) {
        return Some(s);
    }
    let property = parent_property(t, e)?;
    let symbol = sem.declaration(property)?;
    let name = t.name(property)?;
    // References to the property in the following siblings (`siblings(forward = true)`).
    let mut referrers = Vec::new();
    let mut sibling = t.next_sibling(property);
    while let Some(s) = sibling {
        for d in std::iter::once(s).chain(t.descendants(s)) {
            if t.kind(d) == REFERENCE_EXPRESSION && t.node_text(d) == name && sem.reference(d).is_some_and(|r| r == symbol) {
                referrers.push(d);
            }
        }
        sibling = t.next_sibling(s);
    }
    let [single] = referrers[..] else { return None };
    let qualified = qualified_for_receiver(t, single)?;
    if parent_property(t, qualified).is_some() || parent_return(t, qualified).is_some() {
        return t.selector_expression(qualified);
    }
    None
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnnecessaryFilterSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(filter_with_size, "", r#"val x = listOf(1, 2, 3)
    .filter { it > 1 }
    .size"#, ["'filter { it > 1 }' can be replaced by 'count { it > 1 }'"]);
    typed_case!(filter_with_count, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.count()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.count()
val z = "abc".filter { it > 'a' }.count()"#, 3);
    typed_messages!(filter_with_return_and_count, "", r#"fun test(list: List<Int>): Int {
    val x = list.map { it + 1 }.filter { it > 2 }
    return x.count()
}"#, ["'filter { it > 2 }' can be replaced by 'count { it > 2 }'"]);
    typed_messages!(filter_with_assignment_and_count, "", r#"fun test(list: List<Int>): Int {
    val x = list.map { it + 1 }.filter { it > 2 }
    val count = x.count()
    return count + 3
}"#, ["'filter { it > 2 }' can be replaced by 'count { it > 2 }'"]);
    crate::typed_messages_ignored!("resolver gap: String.isEmpty() resolves to the JDK member of the mapped java.lang.String instead of kotlin.text.isEmpty", filter_with_isempty, "", r#"val x = listOf(1, 2, 3).filter { it > 2 }.isEmpty()
val y = "abc".filter { it > 'a' }.isEmpty()"#, ["'filter { it > 2 }' can be replaced by 'none { it > 2 }'", "'filter { it > 'a' }' can be replaced by 'none { it > 'a' }'"]);
    typed_messages!(filter_with_isnotempty, "", r#"val x = listOf(1, 2, 3).filter { it > 2 }.isNotEmpty()
val y = "abc".filter { it > 'a' }.isNotEmpty()"#, ["'filter { it > 2 }' can be replaced by 'any { it > 2 }'", "'filter { it > 'a' }' can be replaced by 'any { it > 'a' }'"]);
    typed_case!(filter_with_any, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.any()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.any()
val z = "abc".filter { it > 'a' }.any()"#, 3);
    typed_case!(filter_with_none, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.none()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.none()
val z = "abc".filter { it > 'a' }.none()"#, 3);
    typed_case!(filter_with_first, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.first()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.first()
val z = "abc".filter { it > 'a' }.first()"#, 3);
    typed_case!(filter_with_firstornull, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.firstOrNull()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.firstOrNull()
val z = "abc".filter { it > 'a' }.firstOrNull()"#, 3);
    typed_case!(filter_with_last, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.last()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.last()
val z = "abc".filter { it > 'a' }.last()"#, 3);
    typed_case!(filter_with_lastornull, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.lastOrNull()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.lastOrNull()
val z = "abc".filter { it > 'a' }.lastOrNull()"#, 3);
    typed_case!(filter_with_single, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.single()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.single()
val z = "abc".filter { it > 'a' }.single()"#, 3);
    typed_case!(filter_with_singleornull, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.singleOrNull()
val y = sequenceOf(1, 2, 3).filter { it > 2 }.singleOrNull()
val z = "abc".filter { it > 'a' }.singleOrNull()"#, 3);
    typed_case!(not_stdlib_count_list_function, "", r#"fun <T> List<T>.count() : Any{
    return Any()
}

val x = listOf<Int>().count()
val y = listOf<Int>().filter { it > 0 }.count()"#, 0);
    typed_case!(not_stdlib_count_sequences_function, "", r#"fun <T> Sequence<T>.count() : Any{
    return Any()
}

val x = listOf<Int>().asSequence().count()
val y = listOf<Int>().asSequence().filter { it > 0 }.count()"#, 0);
    typed_case!(not_stdlib_filter_function, "", r#"fun filter() : List<Any>{
    return emptyList()
}

val x = filter().size"#, 0);
    typed_case!(filter_with_count_2, "", r#"val x = listOf(1, 2, 3)
    .count { it > 2 }"#, 0);
    typed_case!(filter_with_assignment_and_count_2, "", r#"fun test(list: List<Int>): Int {
    val x = list.map { it + 1 }.filter { it > 2 }
    foo(x)
    val count = x.count()
    return count + 3
}
fun foo(list: List<Int>) {}"#, 0);
    typed_case!(none_item, "", r#"val x = listOf(1, 2, 3)
    .none { it > 2 }"#, 0);
    typed_case!(any_item, "", r#"val x = listOf(1, 2, 3)
    .any { it > 2 }"#, 0);
    typed_case!(sequence_with_count, "", r#"val x = listOf(1, 2, 3)
    .asSequence()
    .map { it * 2 }
    .count { it > 1 }"#, 0);
    typed_case!(size_in_another_statement, "", r#"fun foo() {
    val strings = listOf("abc", "cde", "ader")
    val filteredStrings = strings.filter { "a" in it }
    filteredStrings.forEach { println(it) }
    if (filteredStrings.size > 2) {
        println("more than two")
    }
}"#, 0);
    typed_case!(terminal_function_has_an_argument, "", r#"val x = listOf(1, 2, 3).filter { it > 1 }.count { it > 2 }
val y = listOf(1, 2, 3).filter { it > 1 }.singleOrNull { it > 2 }"#, 0);

}
