//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/IfElseBracingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper IfElseBracing.kt
//! (detekt contributors; Apache License 2.0).
//!
//! ktlint only runs this rule by default for the `ktlint_official` code style
//! (`Rule.OfficialCodeStyle`); the detekt wrapper runs it whenever it is active, for any code style.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, IndentConfig, RULE_SET};
use super::multi_line_if_else::{preceding_wrapped_then_indent, wrap_in_block};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IfElseBracing",
            rule_set: RULE_SET,
            description: "All branches must be wrapped in curly braces if any branches are wrapped.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(IfElseBracing { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct IfElseBracing {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

const MESSAGE: &str =
    "All branches of the if statement should be wrapped between braces if at least one branch is wrapped between braces";

impl Rule for IfElseBracing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(IF) {
            // ktlint requires a THEN child (`requireNotNull`); the parser always creates one.
            let Some(then_node) = tree.find_child(node, THEN) else { continue };
            let Some(else_node) = tree.find_child(node, ELSE) else { continue };
            let parent_if_bracing = tree
                .parent(node)
                .filter(|p| tree.kind(*p) == ELSE)
                .and_then(|p| tree.parent(p))
                .is_some_and(|p| has_bracing(tree, Some(p)));
            let then_bracing = has_bracing(tree, Some(then_node));
            let else_bracing = has_bracing(tree, Some(else_node));
            if parent_if_bracing || then_bracing || else_bracing {
                if !then_bracing {
                    self.visit_branch_without_braces(ctx, node, then_node);
                }
                // An else-if is handled when its own IF is visited.
                if !else_bracing && !tree.first_child(else_node).is_some_and(|c| tree.kind(c) == IF) {
                    self.visit_branch_without_braces(ctx, node, else_node);
                }
            }
        }
    }
}

impl IfElseBracing {
    fn visit_branch_without_braces(&self, ctx: &mut FileContext<'_>, if_node: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let offset = tree.first_child(node).map_or(tree.start(node), |c| tree.start(c));
        let indent_config = &self.indent_config;
        // Emitted while visiting the IF node.
        emit_with_fix(ctx, if_node, offset, MESSAGE, || {
            // The THEN of this IF has been wrapped before the ELSE when it had no braces.
            let fallback = preceding_wrapped_then_indent(tree, node, |then| !has_bracing(tree, Some(then)));
            wrap_in_block(tree, node, [RPAR, ELSE_KEYWORD], indent_config, tree.kind(node) == THEN, fallback)
        });
    }
}

/// `ASTNode?.hasBracing()`.
fn has_bracing(tree: &SyntaxTree, node: Option<NodeId>) -> bool {
    let Some(node) = node else { return false };
    match tree.kind(node) {
        BLOCK => true,
        IF => has_bracing(tree, tree.find_child(node, THEN)) || has_bracing(tree, tree.find_child(node, ELSE)),
        _ => has_bracing(tree, tree.first_child(node)),
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/IfElseBracingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "IfElseBracing";

    const MESSAGE: &str =
        "All branches of the if statement should be wrapped between braces if at least one branch is wrapped between braces";

    /// `formattedCode` of the nested class "Given an IF with ELSE-IF".
    const ELSE_IF_FORMATTED_CODE: &str = r#"fun foo(value: Int) {
    if (value > 0) {
        doSomething()
    } else if (value < 0) {
        doSomethingElse()
    } else {
        doSomethingElse2()
    }
}"#;

    /// Given another code style then ktlint_official, and the rule has been enabled explicitly, and IF with inconsistent bracing of the branches
    ///
    /// ktlint's `Rule.OfficialCodeStyle` disabling (the upstream test "Given another code style then
    /// ktlint_official and IF with inconsistent bracing of the branches" expecting no violations) is a
    /// rule engine feature: the detekt wrapper runs the rule for every code style, which is what this
    /// "enabled explicitly" variant asserts.
    #[test]
    fn given_another_code_style_then_ktlint_official_and_the_rule_has_been_enabled_explicitly_and() {
        let code = r#"fun foo() {
    if (true) {
        doSomething()
    } else doSomethingElse()
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        doSomething()
    } else {
        doSomethingElse()
    }
}"#;
        for style in ["android_studio", "intellij_idea"] {
            let t = lint(ID, code).code_style(style);
            t.assert_violations(&[(4, 12, MESSAGE)]);
            t.assert_formatted(formattedcode);
        }
    }

    /// Given an IF without ELSE > Given a then-with-braces and no else-branch then do not reformat
    #[test]
    fn given_an_if_without_else_given_a_then_with_braces_and_no_else_branch_then_do_not_reformat() {
        let code = r#"fun foo() {
    if (true) {
        doSomething()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given an IF without ELSE > Given a then-without-braces and no else-branch then do not reformat
    #[test]
    fn given_an_if_without_else_given_a_then_without_braces_and_no_else_branch_then_do_not_reform() {
        let code = r#"fun foo() {
    if (true) doSomething()
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given an IF with ELSE > Given a then-without-braces and an else-without-braces then do not reformat
    #[test]
    fn given_an_if_with_else_given_a_then_without_braces_and_an_else_without_braces_then_do_not_r() {
        let code = r#"fun foo() {
    if (true)
        doSomething()
    else doSomethingElse()
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given an IF with ELSE > Given a then-with-braces and an else-without-braces then reformat
    #[test]
    fn given_an_if_with_else_given_a_then_with_braces_and_an_else_without_braces_then_reformat() {
        let code = r#"fun foo() {
    if (true) {
        doSomething()
    } else doSomethingElse()
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        doSomething()
    } else {
        doSomethingElse()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(4, 12, "All branches of the if statement should be wrapped between braces if at least one branch is wrapped between braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an IF with ELSE > Given a then-without-braces and an else-with-braces then reformat
    #[test]
    fn given_an_if_with_else_given_a_then_without_braces_and_an_else_with_braces_then_reformat() {
        let code = r#"fun foo() {
    if (true) doSomething() else {
        doSomethingElse()
    }
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        doSomething()
    } else {
        doSomethingElse()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 15, "All branches of the if statement should be wrapped between braces if at least one branch is wrapped between braces")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an IF with ELSE > Given a then-with-braces and an else-with-braces then do not reformat
    #[test]
    fn given_an_if_with_else_given_a_then_with_braces_and_an_else_with_braces_then_do_not_reforma() {
        let code = r#"fun foo() {
    if (true) {
        doSomething()
    } else {
        doSomethingElse()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given an IF with ELSE-IF > Given all branches without-braces then do not reformat
    #[test]
    fn given_an_if_with_else_if_given_all_branches_without_braces_then_do_not_reformat() {
        let code = r#"fun foo(value: Int) {
    if (value > 0)
        doSomething()
    else if (value < 0) doSomethingElse()
    else doSomethingElse2()
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given an IF with ELSE-IF > Given if { -- } else if -- else -- then reformat
    #[test]
    fn given_an_if_with_else_if_given_if_else_if_else_then_reformat() {
        let code = r#"fun foo(value: Int) {
    if (value > 0) {
        doSomething()
    } else if (value < 0)
        doSomethingElse()
    else
        doSomethingElse2()
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(5, 9, MESSAGE), (7, 9, MESSAGE)]);
        t.assert_formatted(ELSE_IF_FORMATTED_CODE);
    }

    /// Given an IF with ELSE-IF > Given if -- else if { -- } else -- then reformat
    #[test]
    fn given_an_if_with_else_if_given_if_else_if_else_then_reformat_2() {
        let code = r#"fun foo(value: Int) {
    if (value > 0)
        doSomething()
    else if (value < 0) {
        doSomethingElse()
    } else
        doSomethingElse2()
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 9, MESSAGE), (7, 9, MESSAGE)]);
        t.assert_formatted(ELSE_IF_FORMATTED_CODE);
    }

    /// Given an IF with ELSE-IF > Given if -- else if -- else { -- } then reformat
    #[test]
    fn given_an_if_with_else_if_given_if_else_if_else_then_reformat_3() {
        let code = r#"fun foo(value: Int) {
    if (value > 0)
        doSomething()
    else if (value < 0)
        doSomethingElse()
    else {
        doSomethingElse2()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 9, MESSAGE), (5, 9, MESSAGE)]);
        t.assert_formatted(ELSE_IF_FORMATTED_CODE);
    }

    /// Given an IF with ELSE-IF > Given if { -- } else if { -- } else -- then reformat
    #[test]
    fn given_an_if_with_else_if_given_if_else_if_else_then_reformat_4() {
        let code = r#"fun foo(value: Int) {
    if (value > 0) {
        doSomething()
    } else if (value < 0) {
        doSomethingElse()
    } else
        doSomethingElse2()
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(7, 9, MESSAGE)]);
        t.assert_formatted(ELSE_IF_FORMATTED_CODE);
    }

    /// Given an IF with ELSE-IF > Given if { -- } else if -- else { -- } then reformat
    #[test]
    fn given_an_if_with_else_if_given_if_else_if_else_then_reformat_5() {
        let code = r#"fun foo(value: Int) {
    if (value > 0) {
        doSomething()
    } else if (value < 0)
        doSomethingElse()
    else {
        doSomethingElse2()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(5, 9, MESSAGE)]);
        t.assert_formatted(ELSE_IF_FORMATTED_CODE);
    }

    /// Given an IF with ELSE-IF > Given if -- else if { -- } else { -- } then reformat
    #[test]
    fn given_an_if_with_else_if_given_if_else_if_else_then_reformat_6() {
        let code = r#"fun foo(value: Int) {
    if (value > 0)
        doSomething()
    else if (value < 0) {
        doSomethingElse()
    } else {
        doSomethingElse2()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 9, MESSAGE)]);
        t.assert_formatted(ELSE_IF_FORMATTED_CODE);
    }

    /// Given an IF with ELSE-IF > Given all branches with braces then do not reformat
    #[test]
    fn given_an_if_with_else_if_given_all_branches_with_braces_then_do_not_reformat() {
        let code = r#"fun foo(value: Int) {
    if (value > 0) {
        doSomething()
    } else if (value < 0) {
        doSomethingElse()
    } else {
        doSomethingElse2()
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Issue 2135 - Given ktlint_official code style and an if statement with and empty THEN block then do not throw a null pointer exception
    #[test]
    fn issue_2135_given_ktlint_official_code_style_and_an_if_statement_with_and_empty_then_block() {
        let code = r#"val foo = if (false) else { bar() }"#;
        let formattedcode = r#"val foo = if (false) {} else { bar() }"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(1, 22, "All branches of the if statement should be wrapped between braces if at least one branch is wrapped between braces")]);
        t.assert_formatted(formattedcode);
    }
}
