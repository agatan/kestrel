//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/InvalidRange.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "InvalidRange",
            rule_set: "potential-bugs",
            description: "If a for loops condition is false before the first iteration, the loop will never get executed.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(InvalidRange { meta: meta.clone() }),
    }
}

struct InvalidRange {
    meta: RuleMeta,
}

/// `(expr as? KtConstantExpression)?.text?.toIntOrNull()`.
fn int_constant(t: &SyntaxTree, expr: Option<NodeId>) -> Option<i32> {
    let e = expr?;
    if !matches!(t.kind(e), NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | INTEGER_CONSTANT) {
        return None;
    }
    t.node_text(e).parse().ok()
}

fn is_invalid_loop_range(t: &SyntaxTree, bin: NodeId) -> bool {
    let Some(lower) = int_constant(t, t.binary_left(bin)) else { return false };
    let Some(upper) = int_constant(t, t.binary_right(bin)) else { return false };
    match t.operation_reference(bin).map(|o| t.node_text(o)) {
        Some("..") => lower > upper,
        Some("downTo") => lower < upper,
        Some("until" | "..<") => lower >= upper,
        _ => false,
    }
}

impl Rule for InvalidRange {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &bin in ctx.nodes(BINARY_EXPRESSION) {
            if is_invalid_loop_range(t, bin) {
                ctx.report(bin, "This loop will never be executed due to its expression.");
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/InvalidRangeSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn does_not_report_correct_bounds_in_for_loop_conditions() {
        let code = r#"
                fun f() {
                    for (i in 2..2) {}
                    for (i in 2 downTo 2) {}
                    for (i in 2 until 3) {}
                    for (i in 2..<3) {}
                    for (i in 2 until 4 step 2) {}
                    for (i in (1+1)..3) { }
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn reports_incorrect_bounds_in_for_loop_conditions() {
        let code = r#"
                fun f() {
                    for (i in 2..1) { }
                    for (i in 1 downTo 2) { }
                    for (i in 2 until 2) { }
                    for (i in 2..<2) { }
                    for (i in 2 until 1 step 2) { }
                }
        "#;
        assert_eq!(findings(code), 5);
    }

    #[test]
    fn reports_nested_loops_with_incorrect_bounds_in_for_loop_conditions() {
        let code = r#"
                fun f() {
                    for (i in 2..2) {
                        for (i in 2..1) { }
                    }
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_for_range_operator() {
        assert_eq!(findings("val r = 2..1"), 1);
    }

    #[test]
    fn does_not_report_binary_expressions_without_an_invalid_range() {
        assert_eq!(findings("val sum = 1 + 2"), 0);
    }
}
