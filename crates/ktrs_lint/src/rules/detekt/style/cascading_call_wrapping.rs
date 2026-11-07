//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/CascadingCallWrapping.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CascadingCallWrapping",
            rule_set: "style",
            description: "If a chained call is wrapped to a new line, subsequent chained calls should be as well.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(CascadingCallWrapping { meta: meta.clone(), include_elvis: config.bool_or("includeElvis", true) })
        },
    }
}

struct CascadingCallWrapping {
    meta: RuleMeta,
    include_elvis: bool,
}

fn is_qualified(t: &SyntaxTree, id: NodeId) -> bool {
    matches!(t.kind(id), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
}

fn is_elvis(t: &SyntaxTree, id: NodeId) -> bool {
    t.kind(id) == BINARY_EXPRESSION && t.operation_token(id) == Some(ELVIS)
}

/// The two operands whose separating text is checked for a line break.
fn operands(t: &SyntaxTree, expr: NodeId) -> Option<(NodeId, NodeId)> {
    if is_qualified(t, expr) {
        Some((t.receiver_expression(expr)?, t.selector_expression(expr)?))
    } else if is_elvis(t, expr) {
        Some((t.binary_left(expr)?, t.binary_right(expr)?))
    } else {
        None
    }
}

/// `containsNewline()`: a line break between the receiver/left operand and the selector/right one.
fn contains_newline(t: &SyntaxTree, expr: NodeId) -> bool {
    let Some((lhs, rhs)) = operands(t, expr) else { return false };
    t.text()[t.node(lhs).end as usize..t.node(rhs).start as usize].contains('\n')
}

/// `receiverContainsNewline()`.
fn receiver_contains_newline(t: &SyntaxTree, expr: NodeId) -> bool {
    let lhs = if is_qualified(t, expr) {
        t.receiver_expression(expr)
    } else if t.kind(expr) == BINARY_EXPRESSION {
        t.binary_left(expr)
    } else {
        None
    };
    let Some(lhs) = lhs else { return false };
    match t.kind(lhs) {
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => contains_newline(t, lhs),
        PREFIX_EXPRESSION | POSTFIX_EXPRESSION => t.unary_base(lhs).is_some_and(|b| is_qualified(t, b) && contains_newline(t, b)),
        _ => false,
    }
}

impl CascadingCallWrapping {
    fn check_expression(&self, ctx: &mut FileContext<'_>, expr: NodeId, call: Option<NodeId>) {
        let t = ctx.tree;
        if contains_newline(t, expr) || !receiver_contains_newline(t, expr) {
            return;
        }
        let call_text = call.map(|c| format!(" `{}`", t.node_text(c))).unwrap_or_default();
        let message = format!("Chained call{call_text} should be wrapped to a new line since preceding calls were.");
        if is_qualified(t, expr) {
            ctx.report(t.selector_expression(expr).unwrap_or(expr), message);
        } else {
            match (t.operation_reference(expr), t.binary_right(expr)) {
                (Some(op), Some(rhs)) => {
                    let (start, end) = (t.node(op).start, t.node(rhs).end);
                    ctx.report_range(expr, start, end, message);
                }
                _ => ctx.report(expr, message),
            }
        }
    }
}

impl Rule for CascadingCallWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION] {
            for &q in ctx.nodes(kind) {
                self.check_expression(ctx, q, t.selector_expression(q));
            }
        }
        if self.include_elvis {
            for &b in ctx.nodes(BINARY_EXPRESSION) {
                if is_elvis(t, b) {
                    self.check_expression(ctx, b, t.binary_right(b));
                }
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/CascadingCallWrappingSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;
    use crate::rules::detekt::test_util::{lint, lint_with, messages, text_locations, trim_indent};

    #[test]
    fn reports_missing_wrapping() {
        let code = trim_indent("\n    val a = 0\n        .plus(0).plus(0).plus(0)\n");
        let f = lint(super::provider(), &code);
        assert_eq!(text_locations(&f), vec![(23, 30)]);
        assert_eq!(messages(&f), vec!["Chained call `plus(0)` should be wrapped to a new line since preceding calls were."]);
    }
    count_case!(does_not_report_when_chained_calls_are_on_a_single_line, "", "val a = 0.plus(0).plus(0)", 0);
    count_case!(does_not_report_wrapped_calls, "", "val a = 0\n    .plus(0)\n    .plus(0)", 0);
    count_case!(does_not_report_unwrapped_initial_calls, "", "val a = 0.plus(0).plus(0)\n    .plus(0)\n    .plus(0)", 0);
    count_case!(reports_missing_wrapping_for_safe_qualified_calls, "", "val a = 0\n    ?.plus(0)?.plus(0)", 1);
    count_case!(reports_missing_wrapping_for_calls_with_non_null_assertions, "", "val a = 0!!\n    .plus(0)!!.plus(0)", 1);
    count_case!(reports_missing_wrapping_for_properties, "", "val a = \"\"\n    .plus(\"\").length\n\nval b = \"\"\n    .length.plus(0)", 2);
    count_case!(multiline_does_not_report_with_wrapping, "", r#"
        val a = 0
            .plus(
                0
            )
            .let {
                0
            }
    "#, 0);
    #[test]
    fn multiline_reports_missing_wrapping() {
        let code = trim_indent(
            r#"
            val a = 0
                .plus(
                    0
                )
                .let {
                    0
                }.plus(
                    0
                )
            "#,
        );
        assert_eq!(text_locations(&lint(super::provider(), &code)), vec![(64, 85)]);
    }
    count_case!(multiline_does_not_report_when_calls_are_multiline_but_never_wrapped, "", "val a = 0.plus(\n    0\n).let {\n    0\n}", 0);
    count_case!(multiline_does_not_report_for_single_multiline_call, "", "val a = 0.plus(\n    0\n)", 0);

    #[test]
    fn elvis_does_not_report_with_wrapping() {
        let code = "val a = 0\n    .plus(0)\n    ?: 0";
        assert!(lint_with(super::provider(), "includeElvis: true", code).is_empty());
        assert!(lint_with(super::provider(), "includeElvis: false", code).is_empty());
    }
    #[test]
    fn elvis_reports_missing_wrapping() {
        let code = "val a = 0\n    .plus(0) ?: 42";
        assert_eq!(text_locations(&lint_with(super::provider(), "includeElvis: true", code)), vec![(23, 28)]);
        assert!(lint_with(super::provider(), "includeElvis: false", code).is_empty());
    }
    #[test]
    fn elvis_reports_missing_wrapping_multiline_call() {
        let code = "val a = 0\n    .plus(0) ?: run {\n  42\n}";
        assert_eq!(text_locations(&lint_with(super::provider(), "includeElvis: true", code)), vec![(23, 38)]);
        assert!(lint_with(super::provider(), "includeElvis: false", code).is_empty());
    }
}
