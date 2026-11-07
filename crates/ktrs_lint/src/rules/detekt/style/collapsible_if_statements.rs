//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/CollapsibleIfStatements.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Two if statements which could be collapsed were detected. \
    These statements can be merged to improve readability.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CollapsibleIfStatements",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(CollapsibleIfStatements { meta: meta.clone() }),
    }
}

struct CollapsibleIfStatements {
    meta: RuleMeta,
}

impl Rule for CollapsibleIfStatements {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &if_ in ctx.nodes(IF) {
            if is_not_else_if_or_else(t, if_) && has_one_if_expression(t, if_) {
                ctx.report(if_, DESCRIPTION);
            }
        }
    }
}

/// No `else` and not the body of a control structure (`KtContainerNodeForControlStructureBody`).
fn is_not_else_if_or_else(t: &SyntaxTree, if_: NodeId) -> bool {
    t.if_else(if_).is_none() && t.parent(if_).is_none_or(|p| !matches!(t.kind(p), THEN | ELSE | BODY))
}

/// `then?.getChildrenOfType<KtExpression>()?.singleOrNull()` is an `if` without `else`.
fn has_one_if_expression(t: &SyntaxTree, if_: NodeId) -> bool {
    let Some(then) = t.if_then(if_) else { return false };
    let mut children = t.expression_children(then);
    match (children.next(), children.next()) {
        (Some(only), None) => t.kind(only) == IF && t.if_else(only).is_none(),
        _ => false,
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/CollapsibleIfStatementsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_if_statements_which_can_be_merged() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) {}
                    // a comment
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_nested_if_statements_which_can_be_merged() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) {
                        if (2 == 2) {}
                    }
                    println()
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_else_if() {
        let code = r#"
            fun f() {
                if (true) {}
                else if (1 == 1) {
                    if (true) {}
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_if_else() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) {}
                } else {}
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_if_elseif_else() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) {}
                } else if (false) {}
                else {}
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_if_with_statements_in_the_if_body() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) ;
                    println()
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_if_else() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) {
                    } else {}
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_if_elseif() {
        let code = r#"
            fun f() {
                if (true) {
                    if (1 == 1) {
                    } else if (2 == 2) {}
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
