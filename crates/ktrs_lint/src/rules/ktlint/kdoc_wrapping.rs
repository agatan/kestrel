//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/KdocWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper KdocWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, emit_with_fix, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "KdocWrapping",
            rule_set: RULE_SET,
            description: "Reports mis-indented code",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(KdocWrapping { meta: meta.clone() }),
    }
}

struct KdocWrapping {
    meta: RuleMeta,
}

impl Rule for KdocWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(DOC_COMMENT) {
            // KDOC_START is the first leaf of the KDoc: its prevLeaf is the KDoc's prevLeaf.
            if tree.kt_prev_leaf(node).is_some_and(|p| !tree.is_white_space_with_newline(p)) {
                emit(ctx, node, tree.start(node), "A KDoc comment after any other element on the same line must be separated by a new line");
            }
            if let Some(next) = tree.kt_next_leaf(node).filter(|n| !tree.is_white_space_with_newline(*n)) {
                emit_with_fix(ctx, node, tree.start(next), "A KDoc comment may not be followed by any other element on that same line", || {
                    vec![upsert_whitespace_after(tree, node, tree.kt_indent(node))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/KdocWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "KdocWrapping";

/// Given a single line KDoc comment that start starts and end on a separate line then do not reformat
#[test]
fn given_a_single_line_kdoc_comment_that_start_starts_and_end_on_a_separate_line_then_do_not() {
    let code = r#"/** Some KDoc comment */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multi line KDoc comment that start starts and end on a separate line then do not reformat
#[test]
fn given_a_multi_line_kdoc_comment_that_start_starts_and_end_on_a_separate_line_then_do_not_r() {
    let code = r#"/**
 * Some KDoc comment
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a KDoc comment followed by a code element on the same line as the KDoc comment ended then split the elements with a new line
#[test]
fn given_a_kdoc_comment_followed_by_a_code_element_on_the_same_line_as_the_kdoc_comment_ended() {
    let code = r#"/** Some KDoc comment 1 */ val foo1 = "foo1"
/** Some KDoc comment 2 */val foo2 = "foo2"
/** Some KDoc comment 3 */ fun foo3() = "foo3"
/** Some KDoc comment 4 */fun foo4() = "foo4""#;
    let formattedcode = r#"/** Some KDoc comment 1 */
val foo1 = "foo1"
/** Some KDoc comment 2 */
val foo2 = "foo2"
/** Some KDoc comment 3 */
fun foo3() = "foo3"
/** Some KDoc comment 4 */
fun foo4() = "foo4""#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 27, "A KDoc comment may not be followed by any other element on that same line"),
        (2, 27, "A KDoc comment may not be followed by any other element on that same line"),
        (3, 27, "A KDoc comment may not be followed by any other element on that same line"),
        (4, 27, "A KDoc comment may not be followed by any other element on that same line"),
    ]);
    t.assert_formatted(formattedcode);
}

/// A KDoc comment containing a newline should start on a new line but is not autocorrected
#[test]
fn a_kdoc_comment_containing_a_newline_should_start_on_a_new_line_but_is_not_autocorrected() {
    let code = r#"val foo = "foo" /** Some KDoc comment
                 * with a newline
                 */"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "A KDoc comment after any other element on the same line must be separated by a new line")]);
}

/// Given a KDoc comment which is indented then keep that indent when wrapping the line
#[test]
fn given_a_kdoc_comment_which_is_indented_then_keep_that_indent_when_wrapping_the_line() {
    let code = r#"fun bar() {
    /** Some KDoc comment */ val foo = "foo"
}"#;
    let formattedcode = r#"fun bar() {
    /** Some KDoc comment */
    val foo = "foo"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 29, "A KDoc comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

/// Issue 2535 - Given a class with a KDoc on the primary constructor instead of on the class name
#[test]
fn issue_2535_given_a_class_with_a_kdoc_on_the_primary_constructor_instead_of_on_the_class_na() {
    let code = r#"class ClassA
    /**
     * some comment
     */(paramA: String)"#;
    let formattedcode = r#"class ClassA
    /**
     * some comment
     */
    (paramA: String)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[(4, 8, "A KDoc comment may not be followed by any other element on that same line")]);
    t.assert_formatted(formattedcode);
}

}
