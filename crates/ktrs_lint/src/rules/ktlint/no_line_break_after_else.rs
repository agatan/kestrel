//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoLineBreakAfterElseRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoLineBreakAfterElse.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoLineBreakAfterElse",
            rule_set: RULE_SET,
            description: "Reports line breaks after else",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoLineBreakAfterElse { meta: meta.clone() }),
    }
}

struct NoLineBreakAfterElse {
    meta: RuleMeta,
}

impl Rule for NoLineBreakAfterElse {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(WHITE_SPACE) {
            if tree.is_white_space_with_newline(node)
                && tree.kt_prev_leaf(node).is_some_and(|p| tree.kind(p) == ELSE_KEYWORD)
                && tree.kt_next_leaf(node).is_some_and(|n| matches!(tree.kind(n), IF_KEYWORD | LBRACE))
            {
                emit_with_fix(ctx, node, tree.start(node) + 1, "Unexpected line break after \"else\"", || {
                    vec![replace(tree, node, " ")]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoLineBreakAfterElseRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoLineBreakAfterElse";

    /// Given an else-if with a linebreak between the else and if then do return a lint error
    #[test]
    fn given_an_else_if_with_a_linebreak_between_the_else_and_if_then_do_return_a_lint_error() {
        let code = r#"fun funA() {
    if (conditionA()) {
        doSomething()
    } else
    if (conditionB()) {
        doAnotherThing()
    }
}"#;
        let formattedcode = r#"fun funA() {
    if (conditionA()) {
        doSomething()
    } else if (conditionB()) {
        doAnotherThing()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 1, "Unexpected line break after \"else\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a valid if-else-if statement then do not return lint errors
    #[test]
    fn given_a_valid_if_else_if_statement_then_do_not_return_lint_errors() {
        let code = r#"fun funA() {
    if (conditionA()) {
        doSomething()
    } else if (conditionB()) {
        doAnotherThing()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a valid if-else statement then do not return lint errors
    #[test]
    fn given_a_valid_if_else_statement_then_do_not_return_lint_errors() {
        let code = r#"fun funA() {
    if (conditionA()) {
        doSomething()
    } else {
        doAnotherThing()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a new line between the else and the opening brace of the block then do return a lint error
    #[test]
    fn given_a_new_line_between_the_else_and_the_opening_brace_of_the_block_then_do_return_a_lint() {
        let code = r#"fun funA() {
    if (conditionA()) {
        doSomething()
    } else
    {
        doAnotherThing()
    }
}"#;
        let formattedcode = r#"fun funA() {
    if (conditionA()) {
        doSomething()
    } else {
        doAnotherThing()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 1, "Unexpected line break after \"else\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an if-else statement not using blocks around the branch(es) then do not return a lint errors
    #[test]
    fn given_an_if_else_statement_not_using_blocks_around_the_branch_es_then_do_not_return_a_lint() {
        let code = r#"fun funA() {
    if (conditionA()) doSomething() else doAnotherThing()
    if (conditionA())
        doSomething()
    if (conditionA()) {
        doSomething()
    } else
        doAnotherThing()
    if (conditionA())
        doSomething()
    else {
        doAnotherThing()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
