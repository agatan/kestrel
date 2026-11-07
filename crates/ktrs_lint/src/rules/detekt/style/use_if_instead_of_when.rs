//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseIfInsteadOfWhen.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UseIfInsteadOfWhen",
            rule_set: "style",
            description: "Binary expressions are better expressed using an `if` expression than a `when` expression.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UseIfInsteadOfWhen {
                meta: meta.clone(),
                ignore_when_containing_variable_declaration: config.bool_or("ignoreWhenContainingVariableDeclaration", false),
            })
        },
    }
}

struct UseIfInsteadOfWhen {
    meta: RuleMeta,
    ignore_when_containing_variable_declaration: bool,
}

impl Rule for UseIfInsteadOfWhen {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &when in ctx.nodes(WHEN) {
            // `subjectExpression is KtProperty`: `when (val x = ...)`.
            if self.ignore_when_containing_variable_declaration && t.first_child_of_kind(when, PROPERTY).is_some() {
                continue;
            }
            let entries: Vec<_> = t.children_of_kind(when, WHEN_ENTRY).collect();
            if entries.len() != 2 {
                continue;
            }
            // `elseExpression`: the expression of the first `else` entry.
            let else_expression = entries
                .iter()
                .find(|e| t.first_child_of_kind(**e, ELSE_KEYWORD).is_some())
                .and_then(|e| t.first_expression_child(*e));
            let has_multi_condition = entries.iter().any(|e| {
                t.children(*e)
                    .filter(|c| matches!(t.kind(*c), WHEN_CONDITION_EXPRESSION | WHEN_CONDITION_IS_PATTERN | WHEN_CONDITION_IN_RANGE))
                    .count()
                    > 1
            });
            if else_expression.is_some() && !has_multi_condition {
                ctx.report(when, "Prefer using 'if' for binary conditions instead of 'when'.");
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseIfInsteadOfWhenSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    #[test]
    fn reports_when_using_two_branches() {
        let code = trim_indent(
            r#"
            fun function(): Boolean? {
                val x = null
                when (x) {
                    null -> return true
                    else -> return false
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_report_when_using_one_branch() {
        let code = trim_indent(
            r#"
            fun function(): Boolean? {
                val x = null
                when (x) {
                    else -> return false
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_when_using_more_than_two_branches() {
        let code = trim_indent(
            r#"
            fun function(): Boolean? {
                val x = null
                when (x) {
                    null -> return true
                    3 -> return null
                    else -> return false
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_when_second_branch_is_not_else() {
        let code = trim_indent(
            r#"
            fun function(): Boolean? {
                val x = null
                when (x) {
                    null -> return true
                    3 -> return null
                }
                return false
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    const SELECT: &str = r#"
        enum class Type {
            HYDRO,
            PYRO
        }

        fun select(t: Type) {
            when (val i = t.ordinal) {
                0 -> 1
                else -> 42
            }
        }
    "#;

    #[test]
    fn does_not_report_when_variable_declaration_is_present_in_subject_expression_when_flag_is_true() {
        let findings = lint_with(super::provider(), "ignoreWhenContainingVariableDeclaration: true", &trim_indent(SELECT));
        assert!(findings.is_empty());
    }

    #[test]
    fn does_report_when_variable_declaration_is_present_in_subject_expression_when_flag_is_false() {
        let findings = lint_with(super::provider(), "ignoreWhenContainingVariableDeclaration: false", &trim_indent(SELECT));
        assert_eq!(findings.len(), 1);
    }
}
