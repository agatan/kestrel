//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MixedConditionOperatorsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper MixedConditionOperators.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MixedConditionOperators",
            rule_set: RULE_SET,
            description: "Conditions should not use a both '&&' and '||' operators between operators at the same level",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(MixedConditionOperators { meta: meta.clone() }),
    }
}

struct MixedConditionOperators {
    meta: RuleMeta,
}

impl Rule for MixedConditionOperators {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(BINARY_EXPRESSION) {
            // `isLogicalBinaryExpression() && isPartOfExpressionUsingDifferentLogicalOperators()`.
            let Some(first) = logical_operation(tree, node) else { continue };
            if !any_parent_binary_expression(tree, node, |p| logical_operation(tree, p).is_some_and(|op| op != first)) {
                continue;
            }
            // The outermost binary expression of the chain (`parent { BINARY && parent !is BINARY }`).
            let root = tree.parent_matching(node, |p| {
                tree.kind(p) == BINARY_EXPRESSION && tree.parent(p).is_none_or(|pp| tree.kind(pp) != BINARY_EXPRESSION)
            });
            if let Some(root) = root {
                emit(
                    ctx,
                    node,
                    tree.start(root),
                    "A condition with mixed usage of '&&' and '||' is hard to read. Use parenthesis to clarify the (sub)condition.",
                );
            }
        }
    }
}

/// `findOperationElementTypeOrNull()`: the `&&`/`||` operator of a binary expression.
fn logical_operation(tree: &SyntaxTree, node: NodeId) -> Option<SyntaxKind> {
    let op = tree.find_child(node, OPERATION_REFERENCE)?;
    tree.first_child(op).map(|t| tree.kind(t)).filter(|k| matches!(k, OROR | ANDAND))
}

/// `anyParentBinaryExpression(predicate)`: `node` and its chain of binary expression parents.
fn any_parent_binary_expression(tree: &SyntaxTree, node: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> bool {
    let mut current = Some(node);
    while let Some(c) = current.filter(|c| tree.kind(*c) == BINARY_EXPRESSION) {
        if pred(c) {
            return true;
        }
        current = tree.parent(c);
    }
    false
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MixedConditionOperatorsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "MixedConditionOperators";

    /// Given a single line condition with mixed logical operators in the same expression
    #[test]
    fn given_a_single_line_condition_with_mixed_logical_operators_in_the_same_expression() {
        let code = r#"val foo = bar1 && bar2 || bar3"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "A condition with mixed usage of '&&' and '||' is hard to read. Use parenthesis to clarify the (sub)condition.")]);
    }

    /// Given a multiline condition with mixed logical operators in the same expression
    #[test]
    fn given_a_multiline_condition_with_mixed_logical_operators_in_the_same_expression() {
        let code = r#"val foo = bar1 &&
    bar2 ||
    bar3"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "A condition with mixed usage of '&&' and '||' is hard to read. Use parenthesis to clarify the (sub)condition.")]);
    }

    /// Given a condition same logical operators in the expression but a different operator in a subexpression
    #[test]
    fn given_a_condition_same_logical_operators_in_the_expression_but_a_different_operator_in_a_s() {
        let code = r#"val foo = bar1 && (bar2 || bar3) && bar4"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a condition same logical operators in the expression and different operators in a subexpression
    #[test]
    fn given_a_condition_same_logical_operators_in_the_expression_and_different_operators_in_a_su() {
        let code = r#"val foo = bar1 && (bar2 || bar3 && bar4) && bar5"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 20, "A condition with mixed usage of '&&' and '||' is hard to read. Use parenthesis to clarify the (sub)condition.")]);
    }

    /// Given an assignment with a condition using only one type of operation reference than do not report a violation
    #[test]
    fn given_an_assignment_with_a_condition_using_only_one_type_of_operation_reference_than_do_no() {
        let code = r#"var foo = false
fun foo() {
    foo = bar1 && bar2 && bar3
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

}
