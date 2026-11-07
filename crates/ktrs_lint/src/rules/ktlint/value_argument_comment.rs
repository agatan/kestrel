//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ValueArgumentCommentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ValueArgumentComment.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ValueArgumentComment",
            rule_set: RULE_SET,
            description: "Detect discouraged value argument comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ValueArgumentComment { meta: meta.clone() }),
    }
}

struct ValueArgumentComment {
    meta: RuleMeta,
}

impl Rule for ValueArgumentComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT] {
            for &node in ctx.nodes(kind) {
                if tree.parent(node).is_some_and(|p| tree.kind(p) == VALUE_ARGUMENT) {
                    emit(
                        ctx,
                        node,
                        tree.start(node),
                        "A (block or EOL) comment inside or on same line after a 'value_argument' is not allowed. It may be placed on a separate line above.",
                    );
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ValueArgumentCommentRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ValueArgumentComment";

/// Given a block comment inside a value argument
#[test]
fn given_a_block_comment_inside_a_value_argument() {
    let code = r#"val foo = foo(
    bar /* some comment */ = "bar"
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 9, "A (block or EOL) comment inside or on same line after a 'value_argument' is not allowed. It may be placed on a separate line above.")]);
}

/// Given an EOL comment inside a value argument
#[test]
fn given_an_eol_comment_inside_a_value_argument() {
    let code = r#"val foo = foo(
    bar // some comment
        = "bar"
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 9, "A (block or EOL) comment inside or on same line after a 'value_argument' is not allowed. It may be placed on a separate line above.")]);
}

/// Given a comment as only child of value argument list
#[test]
fn given_a_comment_as_only_child_of_value_argument_list() {
    let code = r#"val foo1 = foo(
    // some comment
)
val foo2 = foo(
    /* some comment */
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment on separate line before value argument ast node
#[test]
fn given_a_comment_on_separate_line_before_value_argument_ast_node() {
    let code = r#"val foo1 = foo(
    // some comment
    "bar"
)
val foo2 = foo(
    /* some comment */
    "bar"
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment as last node of value argument list
#[test]
fn given_a_comment_as_last_node_of_value_argument_list() {
    let code = r#"val foo1 = foo(
    "bar"
    // some comment
)
val foo1 = foo(
    "bar"
    /* some comment */
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
