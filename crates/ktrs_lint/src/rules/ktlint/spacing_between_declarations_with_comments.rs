//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingBetweenDeclarationsWithCommentsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper SpacingBetweenDeclarationsWithComments.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingBetweenDeclarationsWithComments",
            rule_set: RULE_SET,
            description: "Declarations and declarations with comments should have an empty space between.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingBetweenDeclarationsWithComments { meta: meta.clone() }),
    }
}

struct SpacingBetweenDeclarationsWithComments {
    meta: RuleMeta,
}

impl Rule for SpacingBetweenDeclarationsWithComments {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT, SHEBANG_COMMENT] {
            for &comment in ctx.nodes(kind) {
                let Some(decl) = tree.parent(comment) else { continue };
                // `isTailComment()`
                if tree.start(comment) > tree.start(decl) || !tree.is_declaration(decl) {
                    continue;
                }
                if !tree.prev_code_sibling(decl).is_some_and(|p| tree.is_declaration(p)) {
                    continue;
                }
                let Some(prev) = tree.prev_sibling(decl) else { continue };
                if tree.is_white_space(prev) && tree.node_text(prev).starts_with("\n\n") {
                    continue;
                }
                emit_with_fix(ctx, comment, tree.start(decl), "Declarations and declarations with comments should have an empty space between.", || {
                    let indent = tree.kt_prev_leaf(decl).map(|l| tree.node_text(l).trim_matches('\n')).unwrap_or("");
                    vec![replace(tree, prev, format!("\n\n{indent}"))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingBetweenDeclarationsWithCommentsRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "SpacingBetweenDeclarationsWithComments";

/// Given an EOL comment at top of file should do nothing
#[test]
fn given_an_eol_comment_at_top_of_file_should_do_nothing() {
    let code = r#"// foo
fun foo()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a block comment at top of file should do nothing
#[test]
fn given_a_block_comment_at_top_of_file_should_do_nothing() {
    let code = r#"/*
 * foo
 */
fun foo()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a KDoc at top of file should do nothing
#[test]
fn given_a_kdoc_at_top_of_file_should_do_nothing() {
    let code = r#"/**
 * foo
 */
fun foo()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given multiple EOL comments should do nothing
#[test]
fn given_multiple_eol_comments_should_do_nothing() {
    let code = r#"// boo
// foo
fun foo()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 946 - Given EOL comments not above a declaration should do nothing
#[test]
fn issue_946_given_eol_comments_not_above_a_declaration_should_do_nothing() {
    let code = r#"fun foo() {
    // some comment 1
    bar()
    /*
     * some comment 2
     */
    bar()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 946 - Given EOL comment above declarations then precede the comment above the second and later declarations with a blank line
#[test]
fn issue_946_given_eol_comment_above_declarations_then_precede_the_comment_above_the_second_a() {
    let code = r#"class C {
    fun test() {
        // comment 1
        fun bar1() = 1
        /*
         * comment 2
         */
        fun bar2() = 2
    }
}"#;
    let formattedcode = r#"class C {
    fun test() {
        // comment 1
        fun bar1() = 1

        /*
         * comment 2
         */
        fun bar2() = 2
    }
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(5, 9, "Declarations and declarations with comments should have an empty space between.")]);
    t.assert_formatted(formattedcode);
}

/// Issue 1053 - Given declarations with tail comments should not force blank lines when next line contains a declaration
#[test]
fn issue_1053_given_declarations_with_tail_comments_should_not_force_blank_lines_when_next_li() {
    let code = r#"class SampleClass {

    private val public = "ok" // ok
    private val private = "not_ok" // false positive
    private val halfPublicHalfPrivate = "not_ok" // false positive

    /**
     * Doc 1
     */
    fun one() = 1

    /**
     * Doc 2
     */
    fun two() = 2
    fun three() {
        val public = "ok" // ok
        val private = "not_ok" // false positive
    }
}

enum class SampleEnum {
    One, // ok
    Two, // false positive
    Three, // false positive
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given consecutive declarations, and the second declaration contains an inner comment on a separate line then do nothing
#[test]
fn given_consecutive_declarations_and_the_second_declaration_contains_an_inner_comment_on_a_s() {
    let code = r#"val bar = "bar"
val foo =
    // Some comment
    "foo""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
