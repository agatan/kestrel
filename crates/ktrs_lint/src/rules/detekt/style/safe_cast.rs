//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/SafeCast.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part2::psi_children;
use crate::config::Config;
use crate::psi::{is_expression, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SafeCast",
            rule_set: "style",
            description: "Prefer to use a safe cast instead of if-else-null.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(SafeCast { meta: meta.clone() }),
    }
}

struct SafeCast {
    meta: RuleMeta,
}

impl Rule for SafeCast {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &if_ in ctx.nodes(IF) {
            let Some(condition) = t.if_condition(if_).filter(|c| t.kind(*c) == IS_EXPRESSION) else { continue };
            // `KtIsExpression.leftHandSide` must be a `KtNameReferenceExpression`.
            let Some(lhs) = t.first_expression_child(condition).filter(|l| t.kind(*l) == REFERENCE_EXPRESSION) else { continue };
            let identifier = t.node_text(lhs);
            let then = t.if_then(if_);
            let else_ = t.if_else(if_);
            let result = if t.operation_token(condition) == Some(NOT_IS) {
                is_if_else_null(t, else_, then, identifier)
            } else {
                is_if_else_null(t, then, else_, identifier)
            };
            if result {
                ctx.report(if_, "This cast should be replaced with a safe cast: as?");
            }
        }
    }
}

fn is_if_else_null(t: &SyntaxTree, then: Option<NodeId>, else_: Option<NodeId>, identifier: &str) -> bool {
    single_expression(t, then).is_some_and(|e| t.node_text(e) == identifier)
        && single_expression(t, else_).is_some_and(|e| t.kind(e) == NULL)
}

fn single_expression(t: &SyntaxTree, expr: Option<NodeId>) -> Option<NodeId> {
    let expr = expr?;
    if t.kind(expr) == BLOCK {
        let mut children = psi_children(t, expr);
        let only = children.next()?;
        (children.next().is_none() && is_expression(t.kind(only))).then_some(only)
    } else {
        Some(expr)
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/SafeCastSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_negated_expression() {
        let code = r#"
            fun test(element: Int) {
                val cast = if (element !is Number) {
                    null
                } else {
                    element
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_expression() {
        let code = r#"
            fun test(element: Int) {
                val cast = if (element is Number) {
                    element
                } else {
                    null
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_negated_expression_with_no_braces() {
        let code = r#"
            fun test(element: Int) {
                val cast = if (element !is Number) null else element
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_expression_with_no_braces() {
        let code = r#"
            fun test(element: Int) {
                val cast = if (element is Number) element else null
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_wrong_condition() {
        let code = r#"
            fun test(element: Int) {
                val other = 3
                val cast = if (element == other) {
                    element
                } else {
                    null
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_wrong_else_clause() {
        let code = r#"
            fun test(element: Int) {
                val cast = if (element is Number) {
                    element
                } else {
                    String()
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
