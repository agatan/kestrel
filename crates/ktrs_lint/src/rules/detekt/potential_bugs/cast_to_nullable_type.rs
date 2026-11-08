//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/CastToNullableType.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(CastToNullableType, "CastToNullableType", "potential-bugs", "Use safe cast instead of unsafe cast to nullable types.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(BINARY_WITH_TYPE) {
        let Some(op) = t.operation_reference(e) else { continue };
        if t.operation_token(e) != Some(AS_KEYWORD) {
            continue;
        }
        let Some(left) = t.binary_left(e) else { continue };
        if t.node_text(left) == "null" {
            continue;
        }
        let Some(right) = t.first_child_of_kind(e, TYPE_REFERENCE) else { continue };
        let Some(nullable) = t.type_element(right).filter(|x| t.kind(*x) == NULLABLE_TYPE) else { continue };
        let Some(expression_type) = sem.expression_type(left) else { continue };
        let Some(casted) = sem.type_reference(right).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { continue };
        if expression_type.class_symbol().is_some_and(|c| c.fq_name() == casted) || expression_type.is_subtype_of(&casted) {
            continue;
        }
        let inner = t.children(nullable).find(|c| !t.kind(*c).is_token()).map(|i| t.node_text(i)).unwrap_or("");
        let text = t.node_text(nullable);
        ctx.report(op, format!("Use the safe cast ('as? {inner}') instead of 'as {text}'."));
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/CastToNullableTypeSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(casting_to_nullable_types, "", r#"fun foo(a: Any?) {
    val x: String? = a as String?
}"#, ["Use the safe cast ('as? String') instead of 'as String?'."]);
    typed_case!(casting_to_nullable_parent_types_is_allowed, "", r#"fun foo(a: String?) {
    val x = a as CharSequence?
}"#, 0);
    typed_case!(safe_casting, "", r#"fun foo(a: Any?) {
    val x: String? = a as? String
}"#, 0);
    typed_case!(type_checking, "", r#"fun foo(a: Any?) {
    val x = a is String?
}"#, 0);
    typed_case!(cast_null_to_nullable_type_is_allowed, "", r#"fun foo(a: Any?) {
    val x = null as String?
}"#, 0);
    typed_case!(cast_to_same_type_in_alias_form_allowed, "", r#"typealias Alias = String

fun test(s: String?) {
    @Suppress("USELESS_CAST") // Casts is useful to convert String to typealias.
    val a = s as Alias?
    print(a)
}"#, 0);
    typed_case!(cast_to_parent_type_in_alias_form_allowed, "", r#"typealias Alias = CharSequence

fun test(s: String?) {
    val a = s as Alias?
    print(a)
}"#, 0);
    typed_case!(cast_to_different_type_in_alias_form_not_allowed, "", r#"typealias Alias = String

fun test(s: Any?) {
    val a = s as Alias?
    print(a)
}"#, 1);

}
