//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseAnyOrNoneInsteadOfFind.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseAnyOrNoneInsteadOfFind, "UseAnyOrNoneInsteadOfFind", "style", "Use `any` or `none` instead of `find` and `null` checks.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    let ids: Vec<String> = ["kotlin.collections", "kotlin.sequences", "kotlin.text"]
        .iter()
        .flat_map(|p| ["find", "firstOrNull", "lastOrNull"].map(|n| format!("{p}.{n}")))
        .collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(function_name) = t.callee_expression(call).map(|c| t.node_text(c)) else { continue };
        let qualified_or_this = t.strict_parent_of_kinds(call, &[DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION]).unwrap_or(call);
        let Some(binary) = t
            .strict_parent_of_kinds(qualified_or_this, &[BINARY_EXPRESSION])
            .filter(|b| t.binary_left(*b) == Some(qualified_or_this) || t.binary_right(*b) == Some(qualified_or_this))
        else {
            continue;
        };
        if !is_calling(sem, call, &ids) {
            continue;
        }
        let replacement = if is_non_null_check(t, binary) {
            "any"
        } else if t.is_null_check(binary, true) {
            "none"
        } else {
            continue;
        };
        ctx.report(call, format!("Use '{replacement}' instead of '{function_name}'"));
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseAnyOrNoneInsteadOfFindSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};



}
