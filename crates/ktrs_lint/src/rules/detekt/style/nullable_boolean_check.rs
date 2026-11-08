//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/NullableBooleanCheck.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(NullableBooleanCheck, "NullableBooleanCheck", "style", "Nullable boolean check should use `==` rather than `?:`", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(BINARY_EXPRESSION) {
        if t.operation_token(e) != Some(ELVIS) {
            continue;
        }
        let (Some(left), Some(right)) = (t.binary_left(e), t.binary_right(e)) else { continue };
        if t.kind(right) != BOOLEAN_CONSTANT {
            continue;
        }
        if !sem.expression_type(left).is_some_and(|ty| ty.is_boolean() && ty.is_marked_nullable()) {
            continue;
        }
        let suffix = if t.node_text(right) == "true" { "`!= false` rather than `?: true`" } else { "`== true` rather than `?: false`" };
        let text = t.node_text(e);
        ctx.report(e, format!("The nullable boolean check `{text}` should use {suffix}"));
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/NullableBooleanCheckSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_for_non_constant_fallback, "", r#"import kotlin.random.Random

fun nullableBoolean(): Boolean? = true.takeIf { Random.nextBoolean() }

fun foo(): Boolean {
    return nullableBoolean() ?: Random.nextBoolean()
}"#, 0);
    typed_case!(does_not_report_non_boolean_elvis, "", r#"import kotlin.random.Random

fun nullableInt(): Int? = 42.takeIf { Random.nextBoolean() }

fun foo(): Int {
    return nullableInt() ?: 0
}"#, 0);
    typed_case!(does_not_report_non_elvis_binary_expression, "", r#"import kotlin.random.Random

fun foo(): Boolean {
    return Random.nextBoolean() || false
}"#, 0);

}
