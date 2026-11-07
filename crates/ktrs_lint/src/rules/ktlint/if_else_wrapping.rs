//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/IfElseWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper IfElseWrapping.kt
//! (detekt contributors; Apache License 2.0).
//!
//! ktlint only runs this rule by default for the `ktlint_official` code style
//! (`Rule.OfficialCodeStyle`); the detekt wrapper runs it whenever it is active, for any code style.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, emit_with_fix, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IfElseWrapping",
            rule_set: RULE_SET,
            description: "A single line if-statement may contain no more than one else-branch.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(IfElseWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct IfElseWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for IfElseWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(IF) {
            self.visit_if(ctx, node);
        }
        for kind in [EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT] {
            for &comment in ctx.nodes(kind) {
                if tree.parent(comment).is_some_and(|p| tree.kind(p) == IF) {
                    visit_comment(ctx, comment);
                }
            }
        }
    }
}

impl IfElseWrapping {
    fn visit_if(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let outer_if = outer_if(tree, node);
        let multiline_if = tree.text_contains(outer_if, '\n');
        let nested_if = is_nested_if(tree, outer_if);
        for kind in [THEN, ELSE_KEYWORD, ELSE] {
            if let Some(element) = tree.find_child(node, kind) {
                self.visit_element(ctx, node, element, multiline_if, nested_if);
            }
        }
    }

    fn visit_element(&self, ctx: &mut FileContext<'_>, if_node: NodeId, node: NodeId, multiline_if: bool, nested_if: bool) {
        if !multiline_if {
            visit_branch_single_line_if(ctx, if_node, node);
        }
        if multiline_if || nested_if {
            self.visit_branch(ctx, if_node, node, multiline_if);
        }
    }

    fn visit_branch(&self, ctx: &mut FileContext<'_>, if_node: NodeId, node: NodeId, multiline_if: bool) {
        let tree = ctx.tree;
        let kind = tree.kind(node);
        if multiline_if {
            if is_else_if(tree, node) {
                // Allow "else if" on single line
                return;
            }
            if kind == ELSE_KEYWORD && tree.kt_next_code_leaf(node).is_some_and(|l| tree.kind(l) == LBRACE) {
                // Allow "else {" on single line
                return;
            }
        } else if kind == ELSE && tree.kt_next_code_leaf(node).is_some_and(|l| tree.kind(l) == IF_KEYWORD) {
            // Ignore "else if" as it is reported via another message
            return;
        }

        let target = find_first_node_in_block_to_be_indented(tree, node).unwrap_or(node);
        // `applyIf(THEN/ELSE/ELSE_KEYWORD) { prevLeaf!! }`
        let checked = if matches!(tree.kind(target), THEN | ELSE | ELSE_KEYWORD) {
            let Some(prev) = tree.kt_prev_leaf(target) else { return };
            prev
        } else {
            target
        };
        if tree.is_white_space_with_newline(checked) {
            return;
        }
        let indent_config = &self.indent_config;
        // Expected a newline with indent. Leave it up to the IndentationRule to determine exact indent
        emit_with_fix(ctx, if_node, tree.start(target), "Expected a newline", || {
            let expected_indent = if tree.next_sibling(target).is_some_and(|n| tree.kind(n) == RBRACE) {
                tree.kt_indent(node)
            } else {
                indent_config.sibling_indent_of(tree, node)
            };
            vec![upsert_whitespace_before(tree, target, expected_indent)]
        });
    }
}

fn visit_branch_single_line_if(ctx: &mut FileContext<'_>, if_node: NodeId, node: NodeId) {
    let tree = ctx.tree;
    if tree.find_child(node, BLOCK).is_none() {
        return;
    }
    // The then or else block is part of single line if-statement. To enforce that such statements
    // are readable and simple, blocks are forbidden entirely in single line if-statements.
    // Only THEN/ELSE (composites) can contain a block; `elementType.toString()` is their debug name.
    let name = if tree.kind(node) == THEN { "THEN" } else { "ELSE" };
    emit(
        ctx,
        if_node,
        tree.start(node),
        format!("A single line if-statement should be kept simple. The '{name}' may not be wrapped in a block."),
    );
}

fn is_else_if(tree: &SyntaxTree, node: NodeId) -> bool {
    match tree.kind(node) {
        IF => tree.kt_prev_code_leaf(node).is_some_and(|l| tree.kind(l) == ELSE_KEYWORD),
        ELSE | ELSE_KEYWORD => tree.kt_next_code_leaf(node).is_some_and(|l| tree.kind(l) == IF_KEYWORD),
        _ => false,
    }
}

/// `findFirstNodeInBlockToBeIndented`: the first child of the branch's block that is neither the
/// `{`, nor a comment or the whitespace before a comment. (ktlint's `first` throws when there is
/// none; the closing `}` of a well-formed block always matches.)
fn find_first_node_in_block_to_be_indented(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    let block = tree.find_child(node, BLOCK)?;
    tree.children(block).find(|&c| {
        tree.kind(c) != LBRACE
            && !(tree.is_white_space_without_newline(c) && tree.kt_next_leaf(c).is_some_and(|n| tree.is_part_of_comment(n)))
            && !tree.is_part_of_comment(c)
    })
}

/// `outerIf`: the outermost of the directly nested IF/THEN/ELSE ancestors (or the node itself).
fn outer_if(tree: &SyntaxTree, node: NodeId) -> NodeId {
    tree.ancestors(node).take_while(|a| matches!(tree.kind(*a), IF | THEN | ELSE)).last().unwrap_or(node)
}

fn is_nested_if(tree: &SyntaxTree, node: NodeId) -> bool {
    let first_child_is_if =
        |kind| tree.find_child(node, kind).and_then(|b| tree.first_child(b)).is_some_and(|c| tree.kind(c) == IF);
    first_child_is_if(THEN) || first_child_is_if(ELSE)
}

fn visit_comment(ctx: &mut FileContext<'_>, comment: NodeId) {
    let tree = ctx.tree;
    if tree.between_code_siblings(comment, RPAR, THEN)
        || tree.between_code_siblings(comment, THEN, ELSE_KEYWORD)
        || tree.between_code_siblings(comment, ELSE_KEYWORD, ELSE)
    {
        emit(ctx, comment, tree.start(comment), "No comment expected at this location");
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/IfElseWrappingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "IfElseWrapping";

    // Upstream adds `IndentationRule` as additional rule provider for the whole test class ("Keep
    // formatted code readable"); the formatted code is only asserted where it does not depend on it.

    /// Given a single line if statement without else then do not report a violation
    #[test]
    fn given_a_single_line_if_statement_without_else_then_do_not_report_a_violation() {
        let code = r#"fun foobar() {
    if (true) foo()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a single line if statement with a single else then do not report a violation
    #[test]
    fn given_a_single_line_if_statement_with_a_single_else_then_do_not_report_a_violation() {
        let code = r#"fun foobar() {
    if (true) foo() else bar()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if with THEN, which not wrapped in a block, on the same line as the multiline CONDITION
    #[test]
    fn given_an_if_with_then_which_not_wrapped_in_a_block_on_the_same_line_as_the_multiline_condi() {
        let code = r#"fun foobar() {
    if (true ||
        false
    ) foo()
}"#;
        let formattedcode = r#"fun foobar() {
    if (true ||
        false
    )
        foo()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 7, "Expected a newline")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline if which is properly formatted, then do not report a violation
    #[test]
    fn given_a_multiline_if_which_is_properly_formatted_then_do_not_report_a_violation() {
        let code = r#"fun foobar() {
    if (true) {
        foo()
    } else if (false) {
        bar()
    } else {
        foo()
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline if which is properly formatted but contains a branch without code leaf then do not report a violation
    #[test]
    fn given_a_multiline_if_which_is_properly_formatted_but_contains_a_branch_without_code_leaf_t() {
        let code = r#"fun foobar() {
    if (true) {
        // some-comment
    } else if (false) {
        // some-comment
    } else {
        // some-comment
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline if which is properly formatted but contains a branch starting with EOL-comment then do not report a violation
    #[test]
    fn given_a_multiline_if_which_is_properly_formatted_but_contains_a_branch_starting_with_eol_c() {
        let code = r#"fun foobar() {
    if (true) { // some-comment
        foo()
    } else if (false) { // some-comment
        bar()
    } else { // some-comment
        foo()
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a single line nested if-statement where the inner if is not wrapped in a block > Given it is nested in a THEN
    #[test]
    fn given_a_single_line_nested_if_statement_where_the_inner_if_is_not_wrapped_in_a_block_given() {
        let code = r#"fun foobar() {
    if (true) if (false) foo() else bar()
}"#;
        let formattedcode = r#"fun foobar() {
    if (true)
        if (false)
            foo()
        else
            bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 15, "Expected a newline"),
            (2, 26, "Expected a newline"),
            (2, 32, "Expected a newline"),
            (2, 37, "Expected a newline"),
        ]);
        // The expected format relies on the IndentationRule that the upstream test class adds.
        let _ = formattedcode;
    }

    /// Given a single line nested if-statement where the inner if is not wrapped in a block > Given it is nested in the ELSE
    #[test]
    fn given_a_single_line_nested_if_statement_where_the_inner_if_is_not_wrapped_in_a_block_given_2() {
        let code = r#"fun foobar() {
    if (true) bar() else if (false) foo() else bar()
}"#;
        let formattedcode = r#"fun foobar() {
    if (true)
        bar()
    else if (false)
        foo()
    else
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 15, "Expected a newline"),
            (2, 21, "Expected a newline"),
            (2, 37, "Expected a newline"),
            (2, 43, "Expected a newline"),
            (2, 48, "Expected a newline"),
        ]);
        // The expected format relies on the IndentationRule that the upstream test class adds.
        let _ = formattedcode;
    }

    /// Given a single line if-statement with a branch wrapped in a block > Given the THEN branch is wrapped
    #[test]
    fn given_a_single_line_if_statement_with_a_branch_wrapped_in_a_block_given_the_then_branch_is() {
        let code = r#"fun foobar() {
    if (true) { if (false) foo() else bar() }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 15, "A single line if-statement should be kept simple. The 'THEN' may not be wrapped in a block.")]);
    }

    /// Given a single line if-statement with a branch wrapped in a block > Given the ELSE branch is wrapped
    #[test]
    fn given_a_single_line_if_statement_with_a_branch_wrapped_in_a_block_given_the_else_branch_is() {
        let code = r#"fun foobar() {
    if (true) bar() else { if (false) foo() else bar() }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 26, "A single line if-statement should be kept simple. The 'ELSE' may not be wrapped in a block.")]);
    }

    /// Given an if-else with empty branches
    #[test]
    fn given_an_if_else_with_empty_branches() {
        let code = r#"val foo = if (true) {
} else {
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if-else statement inside a string template which is correctly indented then do not report a violation
    #[test]
    fn given_an_if_else_statement_inside_a_string_template_which_is_correctly_indented_then_do_no() {
        let code = r#"fun foo() {
    logger.log(
        "<-- ${if (true)
            ""
        else
            ' ' +
                "bar"}",
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a comment between IF CONDITION and THEN > Given EOL comment on same line as CONDITION
    #[test]
    fn given_a_comment_between_if_condition_and_then_given_eol_comment_on_same_line_as_condition() {
        let code = r#"fun foo() {
    if (true) // some comment
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 15, "No comment expected at this location")]);
    }

    /// Given a comment between IF CONDITION and THEN > Given EOL comment on line below CONDITION
    #[test]
    fn given_a_comment_between_if_condition_and_then_given_eol_comment_on_line_below_condition() {
        let code = r#"fun foo() {
    if (true)
        // some comment
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 9, "No comment expected at this location")]);
    }

    /// Given a comment between IF CONDITION and THEN > Given block comment on same line as CONDITION
    #[test]
    fn given_a_comment_between_if_condition_and_then_given_block_comment_on_same_line_as_conditio() {
        let code = r#"fun foo() {
    if (true) /* some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 15, "No comment expected at this location")]);
    }

    /// Given a comment between IF CONDITION and THEN > Given block comment on line below CONDITION
    #[test]
    fn given_a_comment_between_if_condition_and_then_given_block_comment_on_line_below_condition() {
        let code = r#"fun foo() {
    if (true)
        /* some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 9, "No comment expected at this location")]);
    }

    /// Given a comment between IF CONDITION and THEN > Given KDOC on same line as CONDITION
    #[test]
    fn given_a_comment_between_if_condition_and_then_given_kdoc_on_same_line_as_condition() {
        let code = r#"fun foo() {
    if (true) /** some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 15, "No comment expected at this location")]);
    }

    /// Given a comment between IF CONDITION and THEN > Given KDOC on line below CONDITION
    #[test]
    fn given_a_comment_between_if_condition_and_then_given_kdoc_on_line_below_condition() {
        let code = r#"fun foo() {
    if (true)
        /** some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 9, "No comment expected at this location")]);
    }

    /// Given a comment between THEN and ELSE > Given EOL comment on same line as THEN
    #[test]
    fn given_a_comment_between_then_and_else_given_eol_comment_on_same_line_as_then() {
        let code = r#"fun foobar() {
    if (true)
        foo() // some comment
    else {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 15, "No comment expected at this location")]);
    }

    /// Given a comment between THEN and ELSE > Given EOL comment on line below THEN
    #[test]
    fn given_a_comment_between_then_and_else_given_eol_comment_on_line_below_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    // some comment
    else {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 5, "No comment expected at this location")]);
    }

    /// Given a comment between THEN and ELSE > Given block comment on same line as THEN
    #[test]
    fn given_a_comment_between_then_and_else_given_block_comment_on_same_line_as_then() {
        let code = r#"fun foobar() {
    if (true)
        foo() /* some comment */
    else {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 15, "No comment expected at this location")]);
    }

    /// Given a comment between THEN and ELSE > Given block comment on line below THEN
    #[test]
    fn given_a_comment_between_then_and_else_given_block_comment_on_line_below_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    /* some comment */
    else {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 5, "No comment expected at this location")]);
    }

    /// Given a comment between THEN and ELSE > Given KDOC on same line as THEN
    #[test]
    fn given_a_comment_between_then_and_else_given_kdoc_on_same_line_as_then() {
        let code = r#"fun foobar() {
    if (true)
        foo() /** some comment */
    else {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 15, "No comment expected at this location")]);
    }

    /// Given a comment between THEN and ELSE > Given KDOC on line below THEN
    #[test]
    fn given_a_comment_between_then_and_else_given_kdoc_on_line_below_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    /** some comment */
    else {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 5, "No comment expected at this location")]);
    }

    /// Given a comment between ELSE KEYWORD and ELSE block > Given EOL comment on same line as THEN
    #[test]
    fn given_a_comment_between_else_keyword_and_else_block_given_eol_comment_on_same_line_as_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    else // some comment
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 10, "No comment expected at this location")]);
    }

    /// Given a comment between ELSE KEYWORD and ELSE block > Given EOL comment on line below THEN
    #[test]
    fn given_a_comment_between_else_keyword_and_else_block_given_eol_comment_on_line_below_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    else
    // some comment
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 5, "No comment expected at this location")]);
    }

    /// Given a comment between ELSE KEYWORD and ELSE block > Given block comment on same line as THEN
    #[test]
    fn given_a_comment_between_else_keyword_and_else_block_given_block_comment_on_same_line_as_th() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    else /* some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 10, "No comment expected at this location")]);
    }

    /// Given a comment between ELSE KEYWORD and ELSE block > Given block comment on line below THEN
    #[test]
    fn given_a_comment_between_else_keyword_and_else_block_given_block_comment_on_line_below_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    else
    /* some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 5, "No comment expected at this location")]);
    }

    /// Given a comment between ELSE KEYWORD and ELSE block > Given KDOC on same line as THEN
    #[test]
    fn given_a_comment_between_else_keyword_and_else_block_given_kdoc_on_same_line_as_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    else /** some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 10, "No comment expected at this location")]);
    }

    /// Given a comment between ELSE KEYWORD and ELSE block > Given KDOC on line below THEN
    #[test]
    fn given_a_comment_between_else_keyword_and_else_block_given_kdoc_on_line_below_then() {
        let code = r#"fun foobar() {
    if (true)
        foo()
    else
    /** some comment */
        bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 5, "No comment expected at this location")]);
    }
}
