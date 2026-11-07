//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseRequireNotNull.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseRequireNotNull, "UseRequireNotNull", "style", "Use requireNotNull() instead of require() for checking not-null.", true, |ctx, sem, meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let is_non_null_arg = t.value_arguments(call).first().and_then(|a| t.argument_expression(*a)).is_some_and(|e| is_non_null_check(t, e));
        if is_non_null_arg && is_calling(sem, call, &["kotlin.require"]) {
            ctx.report(call, meta.description);
        }
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseRequireNotNullSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_messages, typed_starts};

    typed_case!(reports_require_calls_with_a_non_null_check, "", r#"fun test(i: Int?) {
    require(i != null)
}"#, 1);
    typed_case!(reports_require_calls_with_a_non_null_check_that_has_null_on_the_left_side, "", r#"fun test(i: Int?) {
    require(null != i)
}"#, 1);
    typed_case!(does_not_report_a_require_call_without_a_non_null_check, "", r#"fun test(i: Int) {
    require(i > 0)
}"#, 0);

}
