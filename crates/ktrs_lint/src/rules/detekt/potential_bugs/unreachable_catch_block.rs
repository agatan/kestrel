//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnreachableCatchBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UnreachableCatchBlock, "UnreachableCatchBlock", "potential-bugs", "Unreachable catch block detected.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &catch in ctx.nodes(CATCH) {
        let Some(try_expr) = t.parent(catch).filter(|p| t.kind(*p) == TRY) else { continue };
        let previous: Vec<_> = t.children(try_expr).filter(|c| t.kind(*c) == CATCH).take_while(|c| *c != catch).collect();
        if previous.is_empty() {
            continue;
        }
        // `catchParameter?.returnType`.
        let catch_type = |c| {
            let list = t.first_child_of_kind(c, VALUE_PARAMETER_LIST)?;
            let param = t.first_child_of_kind(list, VALUE_PARAMETER)?;
            sem.declaration(param)?.return_type()
        };
        let Some(ty) = catch_type(catch) else { continue };
        if previous.iter().any(|p| catch_type(*p).is_some_and(|prev| ty.is_subtype_of_type(prev))) {
            ctx.report(catch, "This catch block is unreachable.");
        }
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnreachableCatchBlockSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_starts!(reports_a_unreachable_catch_block_that_is_after_the_super_class_catch_block, "", r#"fun test() {
    try {
    } catch (t: Throwable) {
    } catch (e: Exception) {
    }
}"#, [(4, 7)]);
    typed_starts!(reports_a_unreachable_catch_block_that_is_after_the_same_class_catch_block, "", r#"fun test() {
    try {
    } catch (e: Exception) {
    } catch (e: Exception) {
    }
}"#, [(4, 7)]);
    typed_starts!(
        reports_two_unreachable_catch_blocks_that_is_after_the_super_class_catch_block,
        "",
        "fun test() {\n    try {\n    } catch (e: RuntimeException) {\n    } catch (e: IllegalArgumentException) {\n    } catch (e: IllegalStateException) {\n    }\n}",
        [(4, 7), (5, 7)]
    );
    typed_case!(does_not_report_unreachable_catch_block, "", r#"fun test() {
    try {
    } catch (e: IllegalArgumentException) {
    } catch (e: IllegalStateException) {
    } catch (e: RuntimeException) {
    }
}"#, 0);

}
