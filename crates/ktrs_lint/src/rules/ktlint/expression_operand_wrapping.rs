//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ExpressionOperandWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ExpressionOperandWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, upsert_whitespace_after, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExpressionOperandWrapping",
            rule_set: RULE_SET,
            description: "Wraps each operand in a multiline expression to a separate line",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ExpressionOperandWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct ExpressionOperandWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for ExpressionOperandWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(BINARY_EXPRESSION) {
            if !is_binary_expression_with_wrappable_operand(tree, node) || !is_multiline(tree, node) {
                continue;
            }
            let Some(op) = tree.find_child(node, OPERATION_REFERENCE) else { continue };
            let next = tree.next_sibling(op);
            if next.is_some_and(|n| tree.is_white_space_with_newline(n)) {
                continue;
            }
            if next.is_some_and(|n| tree.is_white_space_without_newline(n))
                && next.and_then(|n| tree.next_sibling(n)).is_some_and(|n| tree.kind(n) == EOL_COMMENT)
            {
                continue;
            }
            let offset = tree.end(op) + next.filter(|n| tree.is_white_space(*n)).map_or(0, |n| tree.text_len(n));
            emit_with_fix(ctx, node, offset, "Newline expected before operand in multiline expression", || {
                vec![upsert_whitespace_after(tree, op, self.indent_config.sibling_indent_of(tree, node))]
            });
        }
    }
}

/// `isBinaryExpressionWithWrappableOperand()` (`WRAPPABLE_OPERAND`).
fn is_binary_expression_with_wrappable_operand(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == BINARY_EXPRESSION
        && tree
            .find_child(node, OPERATION_REFERENCE)
            .and_then(|o| tree.first_child(o))
            .is_some_and(|f| matches!(tree.kind(f), ANDAND | OROR | PLUS | MINUS | MUL | DIV))
}

/// `isMultilineOperand()`.
fn is_multiline_operand(tree: &SyntaxTree, node: Option<NodeId>) -> bool {
    node.is_some_and(|n| tree.leaves_in_closed_range(tree.first_leaf(n), tree.last_leaf(n)).any(|l| tree.is_white_space_with_newline(l)))
}

/// `isMultiline()`.
fn is_multiline(tree: &SyntaxTree, node: NodeId) -> bool {
    let lhs = tree.children(node).find(|c| tree.is_code(*c));
    let rhs = tree.children(node).filter(|c| tree.is_code(*c)).last();
    if is_multiline_operand(tree, lhs) || is_multiline_operand(tree, rhs) {
        return true;
    }
    tree.ancestors(node)
        .take_while(|p| is_binary_expression_with_wrappable_operand(tree, *p))
        .any(|p| tree.children(p).any(|c| tree.is_white_space_with_newline(c)))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)]
mod tests {
//! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ExpressionOperandWrappingRuleTest.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust (lint expectations only).
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ExpressionOperandWrapping";

/// Given all operands on the same line
#[test]
fn given_all_operands_on_the_same_line() {
    let t = lint(ID, r#"val foo1 = bar || baz
val foo2 = bar + baz"#);
    t.assert_no_violations();
}

/// Given the right hand side operand is preceded by a space
#[test]
fn given_the_right_hand_side_operand_is_preceded_by_a_space() {
    let t = lint(ID, r#"val foo1 =
    multiLineOperand(
        "bar"
    ) || baz
val foo2 =
    multiLineOperand(
        "bar"
    ) + baz"#);
    t.assert_violations(&[(4, 10, "Newline expected before operand in multiline expression"), (8, 9, "Newline expected before operand in multiline expression")]);
}

/// Given the right hand side operand is not preceded by a whitespace
#[test]
fn given_the_right_hand_side_operand_is_not_preceded_by_a_whitespace() {
    let t = lint(ID, r#"val foo1 =
    multiLineOperand(
        "bar"
    ) ||baz
val foo2 =
    multiLineOperand(
        "bar"
    ) +baz"#);
    t.assert_violations(&[(4, 9, "Newline expected before operand in multiline expression"), (8, 8, "Newline expected before operand in multiline expression")]);
}

/// Given the right hand side operand is preceded by a newline
#[test]
fn given_the_right_hand_side_operand_is_preceded_by_a_newline() {
    let t = lint(ID, r#"val foo1 =
    multiLineOperand(
        "bar"
    ) ||
        baz
val foo2 =
    multiLineOperand(
        "bar"
    ) +
        baz"#);
    t.assert_no_violations();
}

/// Given the operand is preceded by a space
#[test]
fn given_the_operand_is_preceded_by_a_space() {
    let t = lint(ID, r#"val foo1 =
    bar || multiLineOperand(
        "baz"
    )
val foo2 =
    bar + multiLineOperand(
        "baz"
    )"#);
    t.assert_violations(&[(2, 12, "Newline expected before operand in multiline expression"), (6, 11, "Newline expected before operand in multiline expression")]);
}

/// Given the operand is not preceded by a whitespace
#[test]
fn given_the_operand_is_not_preceded_by_a_whitespace() {
    let t = lint(ID, r#"val foo1 =
    bar ||multiLineOperand(
        "baz"
    )
val foo2 =
    bar +multiLineOperand(
        "baz"
    )"#);
    t.assert_violations(&[(2, 11, "Newline expected before operand in multiline expression"), (6, 10, "Newline expected before operand in multiline expression")]);
}

/// Given the operand is preceded by a newline
#[test]
fn given_the_operand_is_preceded_by_a_newline() {
    let t = lint(ID, r#"val foo1 =
    bar ||
        multiLineOperand(
            "baz"
        )
val foo2 =
    bar +
        multiLineOperand(
            "baz"
        )"#);
    t.assert_no_violations();
}

/// Given not all operands are on the same line
#[test]
fn given_not_all_operands_are_on_the_same_line() {
    let t = lint(ID, r#"val foo1 =
    bar1 || bar2 ||
        baz1 || baz2 || baz3
val foo2 =
    bar1 + bar2 +
        baz1 + baz2 + baz3"#);
    t.assert_violations(&[(2, 13, "Newline expected before operand in multiline expression"), (3, 17, "Newline expected before operand in multiline expression"), (3, 25, "Newline expected before operand in multiline expression"), (5, 12, "Newline expected before operand in multiline expression"), (6, 16, "Newline expected before operand in multiline expression"), (6, 23, "Newline expected before operand in multiline expression")]);
}

/// Given first operand is parenthesized
#[test]
fn given_first_operand_is_parenthesized() {
    let t = lint(ID, r#"val foo1 =
    (baz1 && baz2) || bar1 ||
        bar2
val foo2 =
    (baz1 - baz2) + bar1 +
        bar2"#);
    t.assert_violations(&[(2, 23, "Newline expected before operand in multiline expression"), (5, 21, "Newline expected before operand in multiline expression")]);
}

/// Given second operand on first line is parenthesized
#[test]
fn given_second_operand_on_first_line_is_parenthesized() {
    let t = lint(ID, r#"val foo1 =
    bar1 || (baz1 && baz2) ||
        bar2
val foo2 =
    bar1 + (baz1 - baz2) +
        bar2"#);
    t.assert_violations(&[(2, 13, "Newline expected before operand in multiline expression"), (5, 12, "Newline expected before operand in multiline expression")]);
}

/// Given second operand on second line is parenthesized
#[test]
fn given_second_operand_on_second_line_is_parenthesized() {
    let t = lint(ID, r#"val foo1 =
    bar1 ||
        (baz1 && baz2) || bar2
val foo2 =
    bar1 +
        (baz1 - baz2) + bar2"#);
    t.assert_violations(&[(3, 27, "Newline expected before operand in multiline expression"), (6, 25, "Newline expected before operand in multiline expression")]);
}

/// Given last operand on second line is parenthesized
#[test]
fn given_last_operand_on_second_line_is_parenthesized() {
    let t = lint(ID, r#"val foo1 =
    bar1 || bar2 ||
        (baz1 && baz2)
val foo2 =
    bar1 + bar2 +
        (baz1 - baz2)"#);
    t.assert_violations(&[(2, 13, "Newline expected before operand in multiline expression"), (5, 12, "Newline expected before operand in multiline expression")]);
}

/// Given an if-expression containing two simple expression on the same line, and another arithmetic expression on a separate line not exceeding max line length, then wrap on the logical operands only
#[test]
fn given_an_if_expression_containing_two_simple_expression_on_the_same_line_and_another_arith() {
    let t = lint(ID, r#"// Max line length marker:      #
fun foo() {
    if (bar1 || bar2 ||
        baz1 + baz2 + baz3 > baz4
    ) {
        // do something
    }
}"#).set_max_line_length();
    t.assert_violations(&[(3, 17, "Newline expected before operand in multiline expression")]);
}

/// Given a multiline expression containing EOL comments after the wrappable operand the wrap but leave the EOL after the operand on the same line
#[test]
fn given_a_multiline_expression_containing_eol_comments_after_the_wrappable_operand_the_wrap_() {
    let t = lint(ID, r#"val foo1 =
    bar1 || // some comment
        bar2 || // some comment
        (baz1 && baz2) // some comment
val foo2 =
    bar1 + // some comment
        bar2 + // some comment
        (baz1 - baz2) // some comment"#);
    t.assert_no_violations();
}

}
