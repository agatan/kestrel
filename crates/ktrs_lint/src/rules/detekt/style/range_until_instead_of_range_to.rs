//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/RangeUntilInsteadOfRangeTo.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "RangeUntilInsteadOfRangeTo",
            rule_set: "style",
            description: "A `..` call can be replaced with `..<`.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(RangeUntilInsteadOfRangeTo { meta: meta.clone() }),
    }
}

struct RangeUntilInsteadOfRangeTo {
    meta: RuleMeta,
}

impl Rule for RangeUntilInsteadOfRangeTo {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &bin in ctx.nodes(BINARY_EXPRESSION) {
            let is_range_to = t.operation_reference(bin).is_some_and(|op| t.node_text(op) == "..");
            if is_range_to && is_minus_one_expression(t, t.binary_right(bin)) {
                ctx.report(bin, "`..` call can be replaced with `..<`");
            }
        }
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if t.callee_expression(call).is_none_or(|c| t.node_text(c) != "rangeTo") {
                continue;
            }
            let args = t.value_arguments(call);
            if args.len() == 1 && is_minus_one_expression(t, t.argument_expression(args[0])) {
                ctx.report(call, "`rangeTo` call can be replaced with `..<`");
            }
        }
    }
}

/// `left - 1` where `1` is a `KtConstantExpression` (not deparenthesized, like detekt).
fn is_minus_one_expression(t: &SyntaxTree, expr: Option<NodeId>) -> bool {
    let Some(e) = expr else { return false };
    t.kind(e) == BINARY_EXPRESSION
        && t.binary_left(e).is_some()
        && t.operation_token(e) == Some(MINUS)
        && t.binary_right(e).is_some_and(|r| {
            matches!(t.kind(r), INTEGER_CONSTANT | FLOAT_CONSTANT | BOOLEAN_CONSTANT | CHARACTER_CONSTANT | NULL) && t.node_text(r) == "1"
        })
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/RangeUntilInsteadOfRangeToSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    #[test]
    fn reports_for_double_dots_in_for_iterator() {
        let code = trim_indent(
            r#"
            fun f() {
                for (i in 0 .. 10 - 1) {}
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(messages(&findings), ["`..` call can be replaced with `..<`"]);
    }

    #[test]
    fn does_not_report_if_range_to_not_used() {
        let code = trim_indent(
            r#"
            fun f() {
                for (i in 0 ..< 10 - 1) {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_if_upper_value_isnt_a_binary_expression() {
        let code = trim_indent(
            r#"
            fun f() {
                for (i in 0 .. 10) {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_if_not_minus_one() {
        let code = trim_indent(
            r#"
            fun f() {
                for (i in 0 .. 10 + 1) {}
                for (i in 0 .. 10 - 2) {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_for_double_dots() {
        assert_eq!(lint(super::provider(), "val r = 0 .. 10 - 1").len(), 1);
    }

    #[test]
    fn does_not_report_binary_expressions_without_a_range_operator() {
        assert!(lint(super::provider(), "val sum = 1 + 2").is_empty());
    }

    #[test]
    fn reports_for_range_to() {
        let findings = lint(super::provider(), "val r = 0.rangeTo(10 - 1)");
        assert_eq!(messages(&findings), ["`rangeTo` call can be replaced with `..<`"]);
    }
}
