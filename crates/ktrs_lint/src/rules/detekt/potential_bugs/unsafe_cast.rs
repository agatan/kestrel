//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnsafeCast.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UnsafeCast, "UnsafeCast", "potential-bugs", "Cast operator throws an exception if the cast is not possible.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(BINARY_WITH_TYPE) {
        if !matches!(t.operation_token(e), Some(AS_KEYWORD | AS_SAFE)) {
            continue;
        }
        if sem.diagnostics_on(e).any(|d| d.factory == "CAST_NEVER_SUCCEEDS") {
            let left = t.binary_left(e).map(|l| t.node_text(l)).unwrap_or("");
            let right = t.first_child_of_kind(e, TYPE_REFERENCE).map(|r| t.node_text(r)).unwrap_or("");
            ctx.report(e, format!("{left} cast to {right} cannot succeed."));
        }
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnsafeCastSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_cast_that_cannot_succeed, "", r#"fun test(s: String) {
    println(s as Int)
}"#, 1);
    typed_case!(reports_safe_cast_that_cannot_succeed, "", r#"fun test(s: String) {
    println((s as? Int) ?: 0)
}"#, 1);
    typed_case!(does_not_report_cast_that_might_succeed, "", r#"fun test(s: Any) {
    println(s as Int)
}"#, 0);
    typed_case!(does_not_report_safe_cast_that_might_succeed, "", r#"fun test(s: Any) {
    println((s as? Int) ?: 0)
}"#, 0);

}
