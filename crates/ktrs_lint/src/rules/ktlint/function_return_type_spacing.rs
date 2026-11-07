//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionReturnTypeSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper configuration (`maxLineLength`) from detekt-rules-ktlint-wrapper FunctionReturnTypeSpacing.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, max_line_length, remove, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionReturnTypeSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing between colon and return type.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionReturnTypeSpacing { meta: meta.clone(), max_line_length: max_line_length(config) })
        },
    }
}

struct FunctionReturnTypeSpacing {
    meta: RuleMeta,
    max_line_length: usize,
}

impl Rule for FunctionReturnTypeSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FUN) {
            let Some(colon) = tree.find_child(node, COLON) else { continue };
            // removeWhiteSpaceBetweenClosingParenthesisAndColon
            if let Some(ws) = tree.kt_prev_leaf(colon).filter(|l| tree.is_white_space(*l)) {
                emit_with_fix(ctx, node, tree.start(ws), "Unexpected whitespace", || vec![remove(tree, ws)]);
            }
            // fixWhiteSpaceBetweenColonAndReturnType
            let ws_after = tree.kt_next_leaf(colon).filter(|l| tree.is_white_space(*l));
            if ws_after.is_some_and(|ws| tree.node_text(ws) == " ") {
                continue;
            }
            // In case the whitespace contains a newline then replacing it with a single space merges the lines;
            // this is only allowed when the merged lines fit on a single line.
            let new_line_length = length_until_newline(tree, tree.leaves_before(colon))
                + utf16_len(tree.node_text(colon))
                + 1
                + ws_after.map_or(0, |ws| length_until_newline(tree, tree.leaves_after(ws)));
            if new_line_length <= self.max_line_length {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(colon),
                    "Single space expected between colon and return type",
                    || vec![upsert_whitespace_after(tree, colon, " ")],
                );
            }
        }
    }
}

/// `lengthUntilNewline`: summed length of the leaves until the first whitespace containing a newline.
fn length_until_newline(tree: &SyntaxTree, leaves: impl Iterator<Item = NodeId>) -> usize {
    leaves.take_while(|l| !tree.is_white_space_with_newline(*l)).map(|l| utf16_len(tree.node_text(l))).sum()
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionReturnTypeSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunctionReturnTypeSpacing";

    /// Given a function signature without whitespace between the closing parenthesis and the colon of the return type then do not reformat
    #[test]
    fn given_a_function_signature_without_whitespace_between_the_closing_parenthesis_and_the_colo() {
        let code = r#"fun foo(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function signature with at least one space between the closing parenthesis and the colon of the return type then reformat
    #[test]
    fn given_a_function_signature_with_at_least_one_space_between_the_closing_parenthesis_and_the() {
        let code = r#"fun foo() : String = "some-result""#;
        let formattedcode = r#"fun foo(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with a newline between the closing parenthesis and the colon of the return type then reformat
    #[test]
    fn given_a_function_signature_with_a_newline_between_the_closing_parenthesis_and_the_colon_of() {
        let code = r#"fun foo()
    : String = "some-result""#;
        let formattedcode = r#"fun foo(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature without space between the colon and the return type then reformat
    #[test]
    fn given_a_function_signature_without_space_between_the_colon_and_the_return_type_then_reform() {
        let code = r#"fun foo():String = "some-result""#;
        let formattedcode = r#"fun foo(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Single space expected between colon and return type")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with multiple spaces between the colon and the return type then reformat
    #[test]
    fn given_a_function_signature_with_multiple_spaces_between_the_colon_and_the_return_type_then() {
        let code = r#"fun foo():  String = "some-result""#;
        let formattedcode = r#"fun foo(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Single space expected between colon and return type")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with a new line between the colon and the return type then reformat
    #[test]
    fn given_a_function_signature_with_a_new_line_between_the_colon_and_the_return_type_then_refo() {
        let code = r#"fun foo():
    String = "some-result""#;
        let formattedcode = r#"fun foo(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Single space expected between colon and return type")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with a new line between the colon and the return type which when concatenated does not exceed the maximum line length then do reformat
    #[test]
    fn given_a_function_signature_with_a_new_line_between_the_colon_and_the_return_type_which_whe() {
        let code = r#"// Max line length marker:      #
fun foo():
    String = "some-result""#;
        let formattedcode = r#"// Max line length marker:      #
fun foo(): String = "some-result""#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_violations(&[(2, 10, "Single space expected between colon and return type")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with a new line between the colon and the return type which when concatenated does exceed the maximum line length then do not reformat
    #[test]
    fn given_a_function_signature_with_a_new_line_between_the_colon_and_the_return_type_which_whe_2() {
        let code = r#"// Max line length marker:     #
fun foo():
    String = "some-result""#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_no_violations();
    }
}
