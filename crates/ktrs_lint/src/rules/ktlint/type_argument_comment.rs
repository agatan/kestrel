//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeArgumentCommentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper TypeArgumentComment.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeArgumentComment",
            rule_set: RULE_SET,
            description: "Detect discouraged type argument comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(TypeArgumentComment { meta: meta.clone() }),
    }
}

struct TypeArgumentComment {
    meta: RuleMeta,
}

impl Rule for TypeArgumentComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [EOL_COMMENT, BLOCK_COMMENT] {
            for &node in ctx.nodes(kind) {
                let Some(parent) = tree.parent(node) else { continue };
                if tree.kind(parent) == TYPE_PROJECTION {
                    emit(
                        ctx,
                        node,
                        tree.start(node),
                        "A (block or EOL) comment inside or on same line after a 'type_projection' is not allowed. It may be placed on a separate line above.",
                    );
                } else if tree.kind(parent) == TYPE_ARGUMENT_LIST && !tree.kt_prev_leaf(node).is_some_and(|p| tree.is_white_space_with_newline(p)) {
                    emit(ctx, node, tree.start(node), "A comment in a 'type_argument_list' is only allowed when placed on a separate line");
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeArgumentCommentRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "TypeArgumentComment";

/// Given a block comment inside a type projection
#[test]
fn given_a_block_comment_inside_a_type_projection() {
    let code = r#"fun Foo<out /* some comment */ Any>.foo() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 13, "A (block or EOL) comment inside or on same line after a 'type_projection' is not allowed. It may be placed on a separate line above.")]);
}

/// Given a EOL comment inside type projection
#[test]
fn given_a_eol_comment_inside_type_projection() {
    let code = r#"fun Foo<out // some comment
Any>.foo() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 13, "A (block or EOL) comment inside or on same line after a 'type_projection' is not allowed. It may be placed on a separate line above.")]);
}

/// Given a comment on separate line before type projection ast node
#[test]
fn given_a_comment_on_separate_line_before_type_projection_ast_node() {
    let code = r#"val fooBar1: FooBar<
    // some comment
    Foo, Bar>
val fooBar2: FooBar<
    /* some comment */
    Foo, Bar>"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment after a comma on the same line as an type projection ast node
#[test]
fn given_a_comment_after_a_comma_on_the_same_line_as_an_type_projection_ast_node() {
    let code = r#"val fooBar1: FooBar<Foo, // some comment
    Bar>
val fooBar2: FooBar<Foo, /* some comment */
    Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 26, "A comment in a 'type_argument_list' is only allowed when placed on a separate line"),
        (3, 26, "A comment in a 'type_argument_list' is only allowed when placed on a separate line"),
    ]);
}

/// Given a comment as last node of type argument list
#[test]
fn given_a_comment_as_last_node_of_type_argument_list() {
    let code = r#"val fooBar: FooBar<Foo, Bar
    // some comment
>
val fooBar: FooBar<Foo, Bar
    /* some comment */
>"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
