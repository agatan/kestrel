//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/UnnecessaryPartOfBinaryExpression.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use std::collections::HashSet;

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Detects unnecessary checks in binary expressions.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryPartOfBinaryExpression",
            rule_set: "performance",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryPartOfBinaryExpression { meta: meta.clone() }),
    }
}

struct UnnecessaryPartOfBinaryExpression {
    meta: RuleMeta,
}

impl Rule for UnnecessaryPartOfBinaryExpression {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &bin in ctx.nodes(BINARY_EXPRESSION) {
            let Some(operator) = t.operation_token(bin).filter(|o| matches!(o, OROR | ANDAND)) else { continue };
            // Only the outermost expression of a chain of the same operator is checked.
            if t.parent(bin).is_some_and(|p| t.kind(p) == BINARY_EXPRESSION && t.operation_token(p) == Some(operator)) {
                continue;
            }
            let mut operands = Vec::new();
            collect_operands(t, bin, operator, &mut operands);
            // Operand texts without whitespace (Java `\s`).
            let mut seen = HashSet::with_capacity(operands.len());
            let has_duplicate = operands.iter().any(|&e| {
                let text: String = t.node_text(e).chars().filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r')).collect();
                !seen.insert(text)
            });
            if has_duplicate {
                ctx.report(bin, DESCRIPTION);
            }
        }
    }
}

/// Operands of the `operator` chain rooted at `expr` (order is irrelevant for the duplicate
/// check). Iterative, as long `a || b || ...` chains nest deeply.
fn collect_operands(t: &SyntaxTree, expr: NodeId, operator: SyntaxKind, out: &mut Vec<NodeId>) {
    let mut stack = vec![expr];
    while let Some(e) = stack.pop() {
        if t.kind(e) == BINARY_EXPRESSION && t.operation_token(e) == Some(operator) {
            stack.extend(t.binary_left(e));
            stack.extend(t.binary_right(e));
        } else {
            out.push(e);
        }
    }
}

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/UnnecessaryPartOfBinaryExpressionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, reported_texts, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn verify_if_condition_with_several_arguments() {
        let code = r#"
            fun bar() {
                val foo = true
                val baz = false
                if (foo || baz || foo) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn no_report_several_arguments_with_object_foo_math_operator_and_bool_val() {
        let code = r#"
            class Bar(val bar: Boolean)
            fun bar() {
                val foo = true
                val baz = 10
                val bar = Bar(true)

                if (baz < 10 || foo || bar.bar || baz > 10) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn report_several_arguments_with_object_foo_math_operator_and_bool_val() {
        let code = r#"
            class Bar(val bar: Boolean)
            fun bar() {
                val foo = true
                val baz = 10
                val bar = Bar(true)

                if (baz < 10 || foo || bar.bar || baz > 10 || baz < 10) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn not_report_error_if_condition_contains_different_operators() {
        let code = r#"
            fun bar() {
                val foo = true
                val baz = false
                if (foo || baz && foo) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn not_report_error_if_condition_contains_different_operators_with_other_binary_expression() {
        let code = r#"
            fun bar() {
                val foo = 5
                val baz = false
                if (foo < 5 || baz && foo > 5) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn report_error_if_condition_contains_different_operators() {
        let code = trim_indent(
            r#"
            fun bar() {
                val foo = true
                val baz = false
                if (foo || baz && baz) {
                    //TODO
                }
            }
            "#,
        );
        assert_eq!(reported_texts(&lint(super::provider(), &code), &code), ["baz && baz"]);
    }

    #[test]
    fn verify_foo_or_foo_detected() {
        let code = r#"
            fun bar() {
                val foo = true
                if (foo || foo) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_object_foo_or_object_foo_or_object_bar_detected() {
        let code = r#"
            class Bar(val bar: Boolean, val baz: Boolean)
            fun bar() {
                val bar = Bar(true, true)

                if (bar.bar || bar.baz || bar.bar) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_object_foo_or_object_foo_detected() {
        let code = r#"
            class Bar(val bar: Boolean)
            fun bar() {
                val bar = Bar(true)

                if (bar.bar || bar.bar) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_foo_more_5_and_foo_more_5_detected() {
        let code = r#"
            fun bar() {
                val foo = 1
                if (foo > 1 && foo > 1) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_foo_more_5_and_foo_more_5_detected_un_trim() {
        let code = r#"
            fun bar() {
                val foo = 1
                if (foo> 1 && foo >1) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_object_foo_and_object_foo_detected() {
        let code = r#"
            class Bar(val bar: Boolean)

            fun bar() {
                val bar = Bar(true)

                if (bar.bar && bar.bar) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_foo_does_not_report() {
        let code = r#"
            fun bar() {
                val foo = true
                if (foo) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn verify_more_and_less_if_works_as_expected() {
        let code = r#"
            fun bar() {
                val foo = 0
                val bar = 1
                if (foo > bar || foo > 1) {
                    //TODO
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn verify_into_filter_function() {
        let code = r#"
            fun bar() {
                val list = listOf<Int>()

                list.filter { it > 1 || it > 1 }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_into_when() {
        let code = r#"
            fun bar() {
                val foo = true
                when {
                    foo || foo -> {
                    }
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn verify_two_or_into_when() {
        let code = r#"
            fun bar() {
                val foo = true
                val bar = true
                when {
                    foo || bar || foo -> {
                    }
                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn dont_raise_issues_with_pair_creation() {
        let code = r#"
            fun foo() {
                1 to 1
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
