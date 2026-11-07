//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoBlankLinesInChainedMethodCallsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoBlankLinesInChainedMethodCalls.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoBlankLinesInChainedMethodCalls",
            rule_set: RULE_SET,
            description: "Detects blank lines in chained method rules.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoBlankLinesInChainedMethodCalls { meta: meta.clone() }),
    }
}

struct NoBlankLinesInChainedMethodCalls {
    meta: RuleMeta,
}

impl Rule for NoBlankLinesInChainedMethodCalls {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // Whitespace whose parent is a DOT_QUALIFIED_EXPRESSION: iterate the children of those expressions.
        for &dqe in ctx.nodes(DOT_QUALIFIED_EXPRESSION) {
            for node in tree.children(dqe) {
                if !tree.is_white_space(node) {
                    continue;
                }
                let text = tree.node_text(node);
                if !text.contains("\n\n") {
                    continue;
                }
                emit_with_fix(ctx, node, tree.start(node) + 1, "Needless blank line(s)", || {
                    // `"\n" + node.getText().split("\n\n")[1]`
                    let second = text.split("\n\n").nth(1).unwrap_or("");
                    vec![replace(tree, node, format!("\n{second}"))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoBlankLinesInChainedMethodCallsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoBlankLinesInChainedMethodCalls";

    /// single blank line in dot qualified expression returns lint error
    #[test]
    fn single_blank_line_in_dot_qualified_expression_returns_lint_error() {
        let code = r#"fun foo(inputText: String) {
    inputText

        .lowercase(Locale.getDefault())
}"#;
        let formattedcode = r#"fun foo(inputText: String) {
    inputText
        .lowercase(Locale.getDefault())
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 1, "Needless blank line(s)")]);
        t.assert_formatted(formattedcode);
    }

    /// single blank line between statements does not return lint error
    #[test]
    fn single_blank_line_between_statements_does_not_return_lint_error() {
        let code = r#"fun foo(inputText: String) {
    bar()

    bar()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
