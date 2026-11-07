//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunKeywordSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper FunKeywordSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, insert_at, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunKeywordSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing after the fun keyword.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunKeywordSpacing { meta: meta.clone() }),
    }
}

struct FunKeywordSpacing {
    meta: RuleMeta,
}

impl Rule for FunKeywordSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FUN_KEYWORD) {
            let Some(leaf) = tree.kt_next_leaf(node) else { continue };
            match tree.kind(leaf) {
                WHITE_SPACE if tree.node_text(leaf) != " " => {
                    emit_with_fix(ctx, node, tree.start(leaf), "Single space expected after the fun keyword", || {
                        vec![replace(tree, leaf, " ")]
                    });
                }
                // Identifier can only be adjacent to fun keyword in case the identifier is wrapped between backticks:
                //     fun`foo`() {}
                IDENTIFIER => {
                    emit_with_fix(
                        ctx,
                        node,
                        tree.start(leaf),
                        "Space expected between the fun keyword and backtick",
                        || vec![insert_at(tree.start(leaf), " ")],
                    );
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunKeywordSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunKeywordSpacing";

    /// Given a function signature with multiple spaces between the fun keyword and the function name then remove the redundant spaces
    #[test]
    fn given_a_function_signature_with_multiple_spaces_between_the_fun_keyword_and_the_function_n() {
        let code = r#"fun  foo() = "some-result""#;
        let formattedcode = r#"fun foo() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 4, "Single space expected after the fun keyword")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with a newline between the fun keyword and the function name then remove the redundant newline
    #[test]
    fn given_a_function_signature_with_a_newline_between_the_fun_keyword_and_the_function_name_th() {
        let code = r#"fun
foo() = "some-result""#;
        let formattedcode = r#"fun foo() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 4, "Single space expected after the fun keyword")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2879 - Given a function with name between backticks then the fun keyword and name should be separated by a space
    #[test]
    fn issue_2879_given_a_function_with_name_between_backticks_then_the_fun_keyword_and_name_shou() {
        let code = r#"fun`foo or bar`() = "foo""#;
        let formattedcode = r#"fun `foo or bar`() = "foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 4, "Space expected between the fun keyword and backtick")]);
        t.assert_formatted(formattedcode);
    }
}
