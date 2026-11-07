//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ValueParameterCommentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ValueParameterComment.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ValueParameterComment",
            rule_set: RULE_SET,
            description: "Detect discouraged value parameter comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ValueParameterComment { meta: meta.clone() }),
    }
}

struct ValueParameterComment {
    meta: RuleMeta,
}

impl Rule for ValueParameterComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT] {
            for &node in ctx.nodes(kind) {
                let Some(parent) = tree.parent(node).filter(|p| tree.kind(*p) == VALUE_PARAMETER) else { continue };
                if kind == DOC_COMMENT && tree.first_child(parent) == Some(node) {
                    // A KDoc as first child of the value parameter is allowed.
                    continue;
                }
                emit(
                    ctx,
                    node,
                    tree.start(node),
                    "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above.",
                );
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ValueParameterCommentRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ValueParameterComment";

/// Given a kdoc as only child of value parameter list
#[test]
fn given_a_kdoc_as_only_child_of_value_parameter_list() {
    let code = r#"class Foo1(
    // some comment
)
class Foo2(
    /* some comment */
)
"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment as only child of value parameter list
#[test]
fn given_a_comment_as_only_child_of_value_parameter_list() {
    let code = r#"class Foo1(
    // some comment
)
class Foo2(
    /* some comment */
)
"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment on separate line before value parameter ast node
#[test]
fn given_a_comment_on_separate_line_before_value_parameter_ast_node() {
    let code = r#"class Foo1(
    // some comment
    val bar: Bar,
    // some comment
    val bar: Bar,
)
class Foo2(
    /* some comment */
    val bar: Bar,
    /* some comment */
    val bar: Bar,
)
class Foo3(
    /** some comment */
    val bar: Bar,
    /** some comment */
    val bar: Bar,
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a comment inside value parameter ast node
#[test]
fn given_a_comment_inside_value_parameter_ast_node() {
    let code = r#"class Foo1(
    val bar:
        // some comment
        Bar
)
class Foo2(
    val bar: /* some comment */ Bar
)
class Foo3(
    val bar: /** some comment */ Bar
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 9, "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above."),
        (7, 14, "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above."),
        (10, 14, "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above."),
    ]);
}

/// Given a comment as last node of value parameter ast node
#[test]
fn given_a_comment_as_last_node_of_value_parameter_ast_node() {
    let code = r#"class Foo1(
    val bar: Bar // some comment
)
class Foo2(
    val bar: Bar /* some comment */
)
class Foo3(
    val bar: Bar /* some comment */
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 18, "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above."),
        (5, 18, "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above."),
        (8, 18, "A comment inside or on same line after a 'value_parameter' is not allowed. It may be placed on a separate line above."),
    ]);
}

/// Given a comment as last node of value parameter list
#[test]
fn given_a_comment_as_last_node_of_value_parameter_list() {
    let code = r#"class Foo(
    val bar: Bar
    // some comment
)
class Foo(
    val bar: Bar
    /* some comment */
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
