//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeParameterCommentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper TypeParameterComment.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeParameterComment",
            rule_set: RULE_SET,
            description: "Detect discouraged type parameter comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(TypeParameterComment { meta: meta.clone() }),
    }
}

struct TypeParameterComment {
    meta: RuleMeta,
}

impl Rule for TypeParameterComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [EOL_COMMENT, BLOCK_COMMENT] {
            for &node in ctx.nodes(kind) {
                let Some(parent) = tree.parent(node) else { continue };
                if tree.kind(parent) == TYPE_PARAMETER {
                    emit(
                        ctx,
                        node,
                        tree.start(node),
                        "A (block or EOL) comment inside or on same line after a 'type_parameter' is not allowed. It may be placed on a separate line above.",
                    );
                } else if tree.kind(parent) == TYPE_PARAMETER_LIST && !tree.kt_prev_leaf(node).is_some_and(|p| tree.is_white_space_with_newline(p)) {
                    emit(ctx, node, tree.start(node), "A comment in a 'value_argument_list' is only allowed when placed on a separate line");
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeParameterCommentRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "TypeParameterComment";

/// Given a block comment inside a type parameter
#[test]
fn given_a_block_comment_inside_a_type_parameter() {
    let code = r#"class Foo<in /* some comment */ Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 14, "A (block or EOL) comment inside or on same line after a 'type_parameter' is not allowed. It may be placed on a separate line above.")]);
}

/// Given an EOL comment inside a type parameter
#[test]
fn given_an_eol_comment_inside_a_type_parameter() {
    let code = r#"class Foo<in // some comment
Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 14, "A (block or EOL) comment inside or on same line after a 'type_parameter' is not allowed. It may be placed on a separate line above.")]);
}

/// Given a comment on separate line before type parameter ast node
#[test]
fn given_a_comment_on_separate_line_before_type_parameter_ast_node() {
    let code = r#"class Foo1<
    // some comment
    Bar>
class Foo2<
    /* some comment */
    Bar>"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment after, but on the same line as an type parameter ast node
#[test]
fn given_a_comment_after_but_on_the_same_line_as_an_type_parameter_ast_node() {
    let code = r#"class Foo1<
    Bar // some comment
    >
class Foo2<Bar /* some comment */ >"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 9, "A comment in a 'value_argument_list' is only allowed when placed on a separate line"),
        (4, 16, "A comment in a 'value_argument_list' is only allowed when placed on a separate line"),
    ]);
}

/// Given a comment after a comma on the same line as an type parameter ast node
#[test]
fn given_a_comment_after_a_comma_on_the_same_line_as_an_type_parameter_ast_node() {
    let code = r#"class FooBar1<
    Foo, // some comment
    Bar>
class FooBar2<Foo, /* some comment */ Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 10, "A comment in a 'value_argument_list' is only allowed when placed on a separate line"),
        (4, 20, "A comment in a 'value_argument_list' is only allowed when placed on a separate line"),
    ]);
}

/// Given a comment as last node of type parameter list
#[test]
fn given_a_comment_as_last_node_of_type_parameter_list() {
    let code = r#"class FooBar1<
    Foo
    // some comment
    >
class FooBar2<
    Foo
    /* some comment */
    >"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
