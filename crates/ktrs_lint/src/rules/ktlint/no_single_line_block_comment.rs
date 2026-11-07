//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoSingleLineBlockCommentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoSingleLineBlockComment.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, insert_at, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoSingleLineBlockComment",
            rule_set: RULE_SET,
            description: "Reports single block line comments",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoSingleLineBlockComment { meta: meta.clone() }),
    }
}

struct NoSingleLineBlockComment {
    meta: RuleMeta,
}

impl Rule for NoSingleLineBlockComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let nl_or_none = |n: Option<ktrs_syntax::NodeId>| n.is_none_or(|n| tree.is_white_space_with_newline(n));
        for &node in ctx.nodes(BLOCK_COMMENT) {
            if tree.text_contains(node, '\n') {
                continue;
            }
            let after = tree.leaves_after(node).next().filter(|l| tree.is_white_space_without_newline(*l)).unwrap_or(node);
            if !nl_or_none(tree.kt_next_leaf(after)) {
                continue;
            }
            emit_with_fix(ctx, node, tree.start(node), "Replace the block comment with an EOL comment", || {
                let before = tree.leaves_before(node).next().filter(|l| tree.is_white_space_without_newline(*l)).unwrap_or(node);
                let text = tree.node_text(node);
                let content = text.strip_prefix("/*").and_then(|t| t.strip_suffix("*/")).unwrap_or(text).trim();
                let mut edits = Vec::new();
                if !nl_or_none(tree.kt_prev_leaf(before)) && before == node {
                    edits.push(insert_at(tree.start(node), " "));
                }
                edits.push(replace(tree, node, format!("// {content}")));
                edits
            });
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoSingleLineBlockCommentRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoSingleLineBlockComment";

/// Given a single line block comment then replace it with an EOL comment
#[test]
fn given_a_single_line_block_comment_then_replace_it_with_an_eol_comment() {
    let code = r#"fun bar() {
    /* Some comment */
}"#;
    let formattedcode = r#"fun bar() {
    // Some comment
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 5, "Replace the block comment with an EOL comment")]);
    t.assert_formatted(formattedcode);
}

/// Given a multi line block comment that start starts and end on a separate line then do not reformat
#[test]
fn given_a_multi_line_block_comment_that_start_starts_and_end_on_a_separate_line_then_do_not() {
    let code = r#"/*
 * Some comment
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given some code code followed by a block comment on the same line > Given a comment followed by a property and separated with space
#[test]
fn given_some_code_code_followed_by_a_block_comment_on_the_same_line_given_a_comment_followed() {
    let code = r#"val foo = "foo" /* Some comment */"#;
    let formattedcode = r#"val foo = "foo" // Some comment"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "Replace the block comment with an EOL comment")]);
    t.assert_formatted(formattedcode);
}

/// Given some code code followed by a block comment on the same line > Given a comment followed by a property but not separated with space
#[test]
fn given_some_code_code_followed_by_a_block_comment_on_the_same_line_given_a_comment_followed_2() {
    let code = r#"val foo = "foo"/* Some comment */"#;
    let formattedcode = r#"val foo = "foo" // Some comment"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 16, "Replace the block comment with an EOL comment")]);
    t.assert_formatted(formattedcode);
}

/// Given some code code followed by a block comment on the same line > Given a comment followed by a function and separated with space
#[test]
fn given_some_code_code_followed_by_a_block_comment_on_the_same_line_given_a_comment_followed_3() {
    let code = r#"fun foo() = "foo" /* Some comment */"#;
    let formattedcode = r#"fun foo() = "foo" // Some comment"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 19, "Replace the block comment with an EOL comment")]);
    t.assert_formatted(formattedcode);
}

/// Given some code code followed by a block comment on the same line > Given a comment followed by a function but not separated with space
#[test]
fn given_some_code_code_followed_by_a_block_comment_on_the_same_line_given_a_comment_followed_4() {
    let code = r#"fun foo() = "foo"/* Some comment */"#;
    let formattedcode = r#"fun foo() = "foo" // Some comment"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 18, "Replace the block comment with an EOL comment")]);
    t.assert_formatted(formattedcode);
}

/// Given a block comment that does not contain a newline and which is after some code om the same line is changed to an EOL comment
#[test]
fn given_a_block_comment_that_does_not_contain_a_newline_and_which_is_after_some_code_om_the() {
    let code = r#"val foo = "foo" /* Some comment */"#;
    let formattedcode = r#"val foo = "foo" // Some comment"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "Replace the block comment with an EOL comment")]);
    t.assert_formatted(formattedcode);
}

/// Given a single line block containing a block comment then do not reformat
#[test]
fn given_a_single_line_block_containing_a_block_comment_then_do_not_reformat() {
    let code = r#"val foo = { /* no-op */ }"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

}
