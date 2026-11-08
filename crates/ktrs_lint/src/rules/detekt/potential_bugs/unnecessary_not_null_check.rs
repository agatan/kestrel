//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnnecessaryNotNullCheck.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UnnecessaryNotNullCheck, "UnnecessaryNotNullCheck", "potential-bugs", "Remove unnecessary not-null checks on non-null types.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(callee) = t.callee_expression(call) else { continue };
        let Some(argument) = t.value_arguments(call).first().and_then(|a| t.argument_expression(*a)) else { continue };
        if !is_calling(sem, call, &["kotlin.requireNotNull", "kotlin.checkNotNull"]) {
            continue;
        }
        if sem.expression_type(call).is_some_and(|ty| ty.can_be_null()) || sem.expression_type(argument).is_some_and(|ty| ty.can_be_null()) {
            continue;
        }
        ctx.report(call, format!("Using `{}` on non-null `{}` is unnecessary", t.node_text(callee), t.node_text(argument)));
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnnecessaryNotNullCheckSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};



}
