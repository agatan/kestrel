//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/CommentWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper CommentWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, emit_with_fix, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CommentWrapping",
            rule_set: RULE_SET,
            description: "Reports mis-indented code",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(CommentWrapping { meta: meta.clone() }),
    }
}

struct CommentWrapping {
    meta: RuleMeta,
}

impl Rule for CommentWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let nl_or_none = |n: Option<ktrs_syntax::NodeId>| n.is_none_or(|n| tree.is_white_space_with_newline(n));
        for &node in ctx.nodes(BLOCK_COMMENT) {
            let before = tree.leaves_before(node).next().filter(|l| tree.is_white_space_without_newline(*l)).unwrap_or(node);
            let after = tree.leaves_after(node).next().filter(|l| tree.is_white_space_without_newline(*l)).unwrap_or(node);
            let before_prev = tree.kt_prev_leaf(before);
            let after_next = tree.kt_next_leaf(after);
            if !nl_or_none(before_prev) && !nl_or_none(after_next) {
                if tree.has_newline_in_closed_range(before, after) {
                    emit(
                        ctx,
                        node,
                        tree.start(node),
                        "A block comment starting on same line as another element and ending on another line before another element is disallowed",
                    );
                } else if before_prev.is_some_and(|p| tree.kind(p) == LBRACE) && after_next.is_some_and(|n| tree.kind(n) == RBRACE) {
                } else {
                    emit(ctx, node, tree.start(node), "A block comment in between other elements on the same line is disallowed");
                }
                continue;
            }
            if !nl_or_none(before_prev) && tree.text_contains(node, '\n') {
                emit(ctx, node, tree.start(node), "A block comment after any other element on the same line must be separated by a new line");
            }
            if let Some(next) = after_next.filter(|n| !tree.is_white_space_with_newline(*n)) {
                emit_with_fix(ctx, node, tree.start(next), "A block comment may not be followed by any other element on that same line", || {
                    vec![upsert_whitespace_before(tree, next, tree.kt_indent(node))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/CommentWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "CommentWrapping";

/// Given a multi line block comment that start starts and end on a separate line then do not reformat
#[test]
fn given_a_multi_line_block_comment_that_start_starts_and_end_on_a_separate_line_then_do_not() {
    let code = r#"/*
 * Some comment
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a block comment followed by a code element on the same line > Given a comment followed by a property and separated with space
#[test]
fn given_a_block_comment_followed_by_a_code_element_on_the_same_line_given_a_comment_followed() {
    let code = r#"/* Some comment */ val foo = "foo""#;
    let formattedcode = r#"/* Some comment */
val foo = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 20, "A block comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

/// Given a block comment followed by a code element on the same line > Given a comment followed by a property but not separated with space
#[test]
fn given_a_block_comment_followed_by_a_code_element_on_the_same_line_given_a_comment_followed_2() {
    let code = r#"/* Some comment */val foo = "foo""#;
    let formattedcode = r#"/* Some comment */
val foo = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 19, "A block comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

/// Given a block comment followed by a code element on the same line > Given a comment followed by a function and separated with space
#[test]
fn given_a_block_comment_followed_by_a_code_element_on_the_same_line_given_a_comment_followed_3() {
    let code = r#"/* Some comment */ fun foo() = "foo""#;
    let formattedcode = r#"/* Some comment */
fun foo() = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 20, "A block comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

/// Given a block comment followed by a code element on the same line > Given a comment followed by a function but not separated with space
#[test]
fn given_a_block_comment_followed_by_a_code_element_on_the_same_line_given_a_comment_followed_4() {
    let code = r#"/* Some comment */fun foo() = "foo""#;
    let formattedcode = r#"/* Some comment */
fun foo() = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 19, "A block comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

/// Given a block comment containing a newline which is preceded by another element on the same line then raise lint error but do not autocorrect
#[test]
fn given_a_block_comment_containing_a_newline_which_is_preceded_by_another_element_on_the_sam() {
    let code = r#"val foo = "foo" /* Some comment
                 * with a newline
                 */"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "A block comment after any other element on the same line must be separated by a new line")]);
}

/// Given a block comment in between code elements on the same line then raise lint error but do not autocorrect
#[test]
fn given_a_block_comment_in_between_code_elements_on_the_same_line_then_raise_lint_error_but() {
    let code = r#"val foo /* some comment */ = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "A block comment in between other elements on the same line is disallowed")]);
}

/// Given a block comment containing a new line and the block is preceded and followed by other code elements then raise lint errors but do not autocorrect
#[test]
fn given_a_block_comment_containing_a_new_line_and_the_block_is_preceded_and_followed_by_othe() {
    let code = r#"val foo /*
some comment
*/ = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "A block comment starting on same line as another element and ending on another line before another element is disallowed")]);
}

/// Given a block comment which is indented then keep that indent when wrapping the line
#[test]
fn given_a_block_comment_which_is_indented_then_keep_that_indent_when_wrapping_the_line() {
    let code = r#"fun bar() {
    /* Some comment */ val foo = "foo"
}"#;
    let formattedcode = r#"fun bar() {
    /* Some comment */
    val foo = "foo"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 24, "A block comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

}
