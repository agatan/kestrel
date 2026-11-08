//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseOrEmpty.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseOrEmpty, "UseOrEmpty", "style", "Use `orEmpty()` call instead of `?:` with empty collection factory methods", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(BINARY_EXPRESSION) {
        if t.operation_token(e) != Some(ELVIS) {
            continue;
        }
        let (Some(left), Some(right)) = (t.binary_left(e), t.binary_right(e)) else { continue };
        if !is_empty_element(t, sem, right) {
            continue;
        }
        let Some(left_type) = sem.expression_type(left) else { continue };
        if !left_type.is_marked_nullable() {
            continue;
        }
        let left_inner = t.deparenthesize(left);
        if t.kind(left_inner) == ARRAY_ACCESS_EXPRESSION {
            if let Some(c) = sem.call(left_inner).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) {
                let s = c.symbol();
                if s.info().modifiers.is_operator && !s.type_parameters().is_empty() {
                    continue;
                }
            }
        }
        let Some(right_class) = sem.expression_type(right).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { continue };
        if !left_type.is_subtype_of(&right_class) {
            continue;
        }
        let text = t.node_text(right);
        ctx.report(e, format!("This '?: {text}' can be replaced with 'orEmpty()' call"));
    }
});

/// `KtExpression.isEmptyElement()`.
fn is_empty_element(t: &ktrs_syntax::SyntaxTree, sem: ktrs_semantic::Semantic<'_>, e: ktrs_syntax::NodeId) -> bool {
    const EMPTY: &[(&str, &str)] = &[
        ("emptyList", "kotlin.collections.emptyList"),
        ("emptySet", "kotlin.collections.emptySet"),
        ("emptyMap", "kotlin.collections.emptyMap"),
        ("emptySequence", "kotlin.sequences.emptySequence"),
        ("emptyArray", "kotlin.emptyArray"),
    ];
    const FACTORY: &[(&str, &str)] = &[
        ("listOf", "kotlin.collections.listOf"),
        ("setOf", "kotlin.collections.setOf"),
        ("mapOf", "kotlin.collections.mapOf"),
        ("sequenceOf", "kotlin.sequences.sequenceOf"),
        ("arrayOf", "kotlin.arrayOf"),
    ];
    match t.kind(e) {
        CALL_EXPRESSION => {
            let Some(callee) = t.callee_expression(e).map(|c| t.node_text(c)) else { return false };
            let empty = EMPTY.iter().find(|(n, _)| *n == callee).map(|x| x.1);
            let factory = FACTORY.iter().find(|(n, _)| *n == callee).map(|x| x.1);
            if empty.is_none() && factory.is_none() {
                return false;
            }
            let Some(fq) = sem.call(e).filter(|c| c.kind() == ktrs_semantic::CallKind::Function).map(|c| c.fq_name()) else { return false };
            Some(fq.as_str()) == empty || (Some(fq.as_str()) == factory && t.value_arguments(e).is_empty())
        }
        STRING_TEMPLATE => t.string_entries(e).is_empty(),
        _ => false,
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseOrEmptySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(empty_string, "", r#"fun test(x: String?) {
    val a = x ?: ""
}"#, 1);
    typed_case!(mutable_list, "", r#"fun test(x: MutableList<Int>?) {
    val a = x ?: emptyList()
}"#, 1);
    typed_case!(indexing_operator_call, "", r#"class C {
    operator fun get(key: String): List<Int>? = null
}
fun test(c: C) {
    c["key"] ?: emptyList()
}"#, 1);
    typed_case!(safe_call_on_java_getter, "", r#"fun test(p: java.util.Properties?) {
    val a = p?.stringPropertyNames() ?: emptySet()
}"#, 1);
    typed_case!(not_null, "", r#"fun test(x: List<Int>) {
    val a = x ?: emptyList()
}"#, 0);
    typed_case!(not_empty, "", r#"fun test(x: List<Int>?) {
    val a = x ?: listOf(1)
}"#, 0);
    typed_case!(different_types, "", r#"fun test(x: List<Int>?) {
    val a = x ?: emptySet()
}
fun test(c: Any?) {
    val x = c ?: emptyList<Int>()
}"#, 0);
    typed_case!(indexing_operator_call_with_type_parameter, "", r#"class C {
    operator fun <T> get(key: String): List<T>? = null
}
fun test(c: C) {
    val x = c["key"] ?: emptyList<Int>()
    val y: List<Int> = c["key"] ?: emptyList()
    val z = (c["key"]) ?: emptyList<Int>()
}"#, 0);

}
