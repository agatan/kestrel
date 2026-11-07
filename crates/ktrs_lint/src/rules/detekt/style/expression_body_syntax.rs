//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ExpressionBodySyntax.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part2::psi_children;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Functions with exact one statement, the return statement, can be rewritten with ExpressionBodySyntax.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExpressionBodySyntax",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ExpressionBodySyntax { meta: meta.clone(), include_line_wrapping: config.bool_or("includeLineWrapping", false) })
        },
    }
}

struct ExpressionBodySyntax {
    meta: RuleMeta,
    include_line_wrapping: bool,
}

impl Rule for ExpressionBodySyntax {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            for getter in [true, false] {
                if let Some(accessor) = t.property_accessor(property, getter) {
                    self.check_for_expression_body_syntax(ctx, accessor);
                }
            }
        }
        for &function in ctx.nodes(FUN) {
            self.check_for_expression_body_syntax(ctx, function);
        }
    }
}

impl ExpressionBodySyntax {
    fn check_for_expression_body_syntax(&self, ctx: &mut FileContext<'_>, declaration: NodeId) {
        let t = ctx.tree;
        let Some(stmt) = t.body_expression(declaration).and_then(|b| single_return_statement(t, b)) else { return };
        if contains_return_in_nullable_arguments_or_when(t, stmt) {
            return;
        }
        if self.include_line_wrapping || !is_line_wrapped(t, stmt) {
            ctx.report(stmt, DESCRIPTION);
        }
    }
}

fn single_return_statement(t: &SyntaxTree, body: NodeId) -> Option<NodeId> {
    if t.kind(body) != BLOCK {
        return None;
    }
    let statements = t.block_statements(body);
    match statements.as_slice() {
        [single] if t.kind(*single) == RETURN => Some(*single),
        _ => None,
    }
}

/// `containsReturnStmtsInNullableArguments() || containsReturnInWhenExpressions()`: a return
/// expression (including `stmt` itself) that is the operand of `?:` or a `when` entry body.
fn contains_return_in_nullable_arguments_or_when(t: &SyntaxTree, stmt: NodeId) -> bool {
    std::iter::once(stmt).chain(t.descendants(stmt)).filter(|d| t.kind(*d) == RETURN).any(|r| {
        t.parent(r).is_some_and(|p| match t.kind(p) {
            WHEN_ENTRY => true,
            BINARY_EXPRESSION => t.operation_token(p) == Some(ELVIS),
            _ => false,
        })
    })
}

fn is_line_wrapped(t: &SyntaxTree, expression: NodeId) -> bool {
    psi_children(t, expression).any(|c| t.node_text(c).contains('\n'))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ExpressionBodySyntaxSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    fn count_wrapping(code: &str) -> usize {
        lint_with(super::provider(), "includeLineWrapping: true", &trim_indent(code)).len()
    }

    #[test]
    fn reports_constant_return() {
        let code = r#"
            fun stuff(): Int {
                return 5
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_return_statements_in_property_getter_and_setter() {
        let code = r#"
            class Test {
                var b: Boolean
                    get() {
                        return true
                    }
                    set(value) {
                        return
                    }
            }
        "#;
        assert_eq!(count(code), 2);
    }

    #[test]
    fn does_not_report_properties_with_no_getter_or_setter_body() {
        let code = r#"
            class Test {
                var b1: Boolean = false
                    get
                    set
                var b2: Boolean = false
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_return_statement_with_method_chain() {
        let code = r#"
            fun stuff(): String {
                return StringBuilder().append(0).toString()
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_return_statements_with_conditionals() {
        let code = r#"
            fun stuff(): Int {
                return if (true) return 5 else return 3
            }
            fun stuff2(): Int {
                return try { return 5 } catch (e: Exception) { return 3 }
            }
        "#;
        assert_eq!(count(code), 2);
    }

    #[test]
    fn does_not_report_multiple_if_statements() {
        let code = r#"
            fun stuff(): Boolean {
                if (true) return true
                return false
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_when_using_shortcut_return() {
        let code = r#"
            fun caller(): String {
                return callee("" as String? ?: return "")
            }

            fun callee(a: String): String = ""
        "#;
        assert_eq!(count(code), 0);
    }

    const MULTILINE_CHAIN: &str = r#"
        fun stuff(): String {
            return StringBuilder()
                .append(1)
                .toString()
        }
    "#;

    #[test]
    fn multiline_method_chain_does_not_report_with_the_default_configuration() {
        assert_eq!(count(MULTILINE_CHAIN), 0);
    }

    #[test]
    fn multiline_method_chain_reports_with_include_line_wrapping_true_configuration() {
        assert_eq!(count_wrapping(MULTILINE_CHAIN), 1);
    }

    const MULTILINE_WHEN: &str = r#"
        fun stuff(arg: Int): Int {
            return when(arg) {
                0 -> 0
                else -> 1
            }
        }
    "#;

    #[test]
    fn multiline_when_does_not_report_with_the_default_configuration() {
        assert_eq!(count(MULTILINE_WHEN), 0);
    }

    #[test]
    fn multiline_when_reports_with_include_line_wrapping_true_configuration() {
        assert_eq!(count_wrapping(MULTILINE_WHEN), 1);
    }

    const RETURN_IN_WHEN: &str = r#"
        fun stuff(): Pair<String, String>? {
            return Pair(
                first = "",
                second = when {
                    true -> ""
                    else -> return null
                }
            )
        }
    "#;

    #[test]
    fn multiple_return_in_when_does_not_report_with_the_default_configuration() {
        assert_eq!(count(RETURN_IN_WHEN), 0);
    }

    #[test]
    fn multiple_return_in_when_does_not_report_with_include_line_wrapping_true_configuration() {
        assert_eq!(count_wrapping(RETURN_IN_WHEN), 0);
    }

    const MULTILINE_IF: &str = r#"
        fun stuff(arg: Int): Int {
            return if (arg == 0) 0
            else 1
        }
    "#;

    #[test]
    fn multiline_if_does_not_report_with_the_default_configuration() {
        assert_eq!(count(MULTILINE_IF), 0);
    }

    #[test]
    fn multiline_if_reports_with_include_line_wrapping_true_configuration() {
        assert_eq!(count_wrapping(MULTILINE_IF), 1);
    }
}
