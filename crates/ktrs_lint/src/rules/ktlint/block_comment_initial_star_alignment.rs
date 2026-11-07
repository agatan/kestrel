//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BlockCommentInitialStarAlignmentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper BlockCommentInitialStarAlignment.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BlockCommentInitialStarAlignment",
            rule_set: RULE_SET,
            description: "Detect the alignment of the initial star in a block comment.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(BlockCommentInitialStarAlignment { meta: meta.clone() }),
    }
}

struct BlockCommentInitialStarAlignment {
    meta: RuleMeta,
}

impl Rule for BlockCommentInitialStarAlignment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(BLOCK_COMMENT) {
            let text = tree.node_text(node);
            if !text.contains('\n') {
                continue;
            }
            let expected = format!("{} *", tree.kt_indent_without_newline(node));
            let mut offset = tree.start(node);
            let mut modified: Vec<String> = Vec::new();
            let mut changed = false;
            for line in text.split('\n') {
                // CONTINUATION_COMMENT_REGEX = ^([\t ]+\*)(.*)$
                let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
                if ws > 0 && line[ws..].starts_with('*') {
                    let prefix = &line[..ws + 1];
                    if prefix != expected {
                        changed = true;
                        let o = offset + prefix.len() as u32;
                        emit_with_fix(ctx, node, o, "Initial star should align with start of block comment", Vec::new);
                        modified.push(format!("{expected}{}", &line[ws + 1..]));
                    } else {
                        modified.push(line.to_owned());
                    }
                } else {
                    modified.push(line.to_owned());
                }
                offset += line.len() as u32 + 1;
            }
            if changed && ctx.autocorrect {
                // All findings of this comment share one edit, attached to the last finding.
                if let Some(f) = ctx.findings.last_mut() {
                    f.edits = vec![replace(tree, node, modified.join("\n"))];
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BlockCommentInitialStarAlignmentRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "BlockCommentInitialStarAlignment";

/// Given a block comment for which the indentation followed by the star already aligns with the star in the first line of the block comment then do not reformat
#[test]
fn given_a_block_comment_for_which_the_indentation_followed_by_the_star_already_aligns_with_t() {
    let code = r#"/*
 * This blocked is formatted well.
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a block comment with a line that does not have an initial star then do not reformat that line
#[test]
fn given_a_block_comment_with_a_line_that_does_not_have_an_initial_star_then_do_not_reformat() {
    let code = r#"/*
          This blocked is formatted well.
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a block comment with a line that contains a star which is preceded by a non-space or non-tab character then do not reformat that line
#[test]
fn given_a_block_comment_with_a_line_that_contains_a_star_which_is_preceded_by_a_non_space_or() {
    let code = r#"/*
       - This line contains a * but it is not the initial *.
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that the initial stars of the block comment are not aligned then reformat
#[test]
fn given_that_the_initial_stars_of_the_block_comment_are_not_aligned_then_reformat() {
    let code = r#"/*
      * This blocked is not formatted well.
    */"#;
    let formattedcode = r#"/*
 * This blocked is not formatted well.
 */"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 8, "Initial star should align with start of block comment"),
        (3, 6, "Initial star should align with start of block comment"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function that contains a block comment for which the initial stars of the block comment are not aligned then reformat
#[test]
fn given_a_function_that_contains_a_block_comment_for_which_the_initial_stars_of_the_block_co() {
    let code = r#"fun foo() {
    /*
          * This blocked is not formatted well.
  * This blocked is not formatted well.
        */
}"#;
    let formattedcode = r#"fun foo() {
    /*
     * This blocked is not formatted well.
     * This blocked is not formatted well.
     */
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 12, "Initial star should align with start of block comment"),
        (4, 4, "Initial star should align with start of block comment"),
        (5, 10, "Initial star should align with start of block comment"),
    ]);
    t.assert_formatted(formattedcode);
}

}
