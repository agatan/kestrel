//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseEmptyCounterpart.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseEmptyCounterpart, "UseEmptyCounterpart", "style", "Instantiation of an object's \"empty\" state should use the object's \"empty\" initializer.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    const COUNTERPARTS: &[(&str, &str)] = &[
        ("kotlin.arrayOf", "emptyArray"),
        ("kotlin.collections.listOf", "emptyList"),
        ("kotlin.collections.listOfNotNull", "emptyList"),
        ("kotlin.collections.mapOf", "emptyMap"),
        ("kotlin.sequences.sequenceOf", "emptySequence"),
        ("kotlin.collections.setOf", "emptySet"),
    ];
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(callee) = t.callee_expression(call).map(|c| t.node_text(c)) else { continue };
        if !COUNTERPARTS.iter().any(|(f, _)| f.rsplit('.').next() == Some(callee)) {
            continue;
        }
        let Some(fq) = sem.call(call).filter(|c| c.kind() == ktrs_semantic::CallKind::Function).map(|c| c.fq_name()) else { continue };
        let Some((_, counterpart)) = COUNTERPARTS.iter().find(|(f, _)| *f == fq) else { continue };
        if t.value_arguments(call).is_empty() {
            let short = fq.rsplit('.').next().unwrap_or("");
            ctx.report(call, format!("{short} can be replaced with {counterpart}"));
        }
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseEmptyCounterpartSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_no_arg_instantiation, "", r#"val array = arrayOf<Any>()
val list = listOf<Any>()
val nonNullList = listOfNotNull<Any>()
val map = mapOf<Any, Any>()
val sequence = sequenceOf<Any>()
val set = setOf<Any>()"#, 6);
    typed_case!(reports_no_arg_instantiation_with_inferred_type_parameters, "", r#"val array: Array<Any> = arrayOf()
val list: List<Any> = listOf()
val list2: List<Any> = listOfNotNull()
val map: Map<Any, Any> = mapOf()
val sequence: Sequence<Any> = sequenceOf()
val set: Set<Any> = setOf()"#, 6);
    typed_case!(does_not_report_empty_instantiation, "", r#"val array = emptyArray<Any>()
val list = emptyList<Any>()
val map = emptyMap<Any, Any>()
val sequence = emptySequence<Any>()
val set = emptySet<Any>()"#, 0);
    typed_case!(does_not_report_instantiation_with_arguments, "", r#"val array = arrayOf(0)
val list = listOf(0)
val nonNullList = listOfNotNull(0)
val map = mapOf(0 to 0)
val sequence = sequenceOf(0)
val set = setOf(0)"#, 0);
    typed_case!(does_not_report_no_arg_custom_function_with_same_name_as_function_with_empty_counterpart, "", r#"fun <T> arrayOf(): Array<T> = TODO()
fun <T> listOf(): List<T> = TODO()
fun <T> listOfNotNull(): List<T> = TODO()
fun <K, V> mapOf(): Map<K, V> = TODO()
fun <T> sequenceOf(): Sequence<T> = TODO()
fun <T> setOf(): Set<T> = TODO()

val array = arrayOf<Any>()
val list = listOf<Any>()
val nonNullList = listOfNotNull<Any>()
val map = mapOf<Any, Any>()
val sequence = sequenceOf<Any>()
val set = setOf<Any>()"#, 0);

}
