//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BlankLineBetweenWhenConditions.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `lineBreakAfterWhenEntries` property from detekt-rules-ktlint-wrapper
//! BlankLineBetweenWhenConditions.kt (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BlankLineBetweenWhenConditions",
            rule_set: RULE_SET,
            description: "Consistently add or remove blank lines between when-conditions in a when-statement",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(BlankLineBetweenWhenConditions {
                meta: meta.clone(),
                line_break_after_when_condition: config.bool_or("lineBreakAfterWhenEntries", true),
            })
        },
    }
}

struct BlankLineBetweenWhenConditions {
    meta: RuleMeta,
    /// `LINE_BREAK_AFTER_WHEN_CONDITION_PROPERTY` (`ij_kotlin_line_break_after_multiline_when_entry`).
    line_break_after_when_condition: bool,
}

impl Rule for BlankLineBetweenWhenConditions {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(WHEN) {
            let add_blank_lines = self.line_break_after_when_condition && has_any_multiline_when_condition(tree, node);
            // Blank lines are only added/removed *between* when-conditions, so the first
            // when-condition is skipped. `prevCodeSibling20` is tracked while iterating forward.
            let mut prev_code_sibling: Option<NodeId> = None;
            let mut is_first_entry = true;
            for child in tree.children(node) {
                if tree.kind(child) == WHEN_ENTRY {
                    if !is_first_entry {
                        if let Some(ws) = prev_code_sibling.and_then(|p| find_whitespace_after(tree, p)) {
                            self.visit_entry(ctx, node, child, ws, add_blank_lines);
                        }
                    }
                    is_first_entry = false;
                }
                if tree.is_code(child) {
                    prev_code_sibling = Some(child);
                }
            }
        }
    }
}

impl BlankLineBetweenWhenConditions {
    fn visit_entry(&self, ctx: &mut FileContext<'_>, node: NodeId, when_entry: NodeId, ws: NodeId, add_blank_lines: bool) {
        let tree = ctx.tree;
        if add_blank_lines {
            if !contains_blank_line(tree, ws) {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(ws) + 1,
                    "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement",
                    || vec![replace(tree, ws, format!("\n{}", tree.kt_indent(when_entry)))],
                );
            }
        } else if contains_blank_line(tree, ws) {
            emit_with_fix(
                ctx,
                node,
                tree.start(ws) + 1,
                "Unexpected blank lines between when-condition if all when-conditions are single lines",
                || vec![replace(tree, ws, format!("\n{}", tree.kt_indent_without_newline(when_entry)))],
            );
        }
    }
}

fn contains_blank_line(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.is_white_space(node) && tree.node_text(node).bytes().filter(|b| *b == b'\n').count() > 1
}

fn has_any_multiline_when_condition(tree: &SyntaxTree, node: NodeId) -> bool {
    // `isPrecededByComment`: `prevSibling { !it.isWhiteSpace20 }?.isPartOfComment20`, tracked
    // while iterating forward.
    let mut prev_non_ws: Option<NodeId> = None;
    for child in tree.children(node) {
        if tree.kind(child) == WHEN_ENTRY
            && (tree.text_contains(child, '\n') || prev_non_ws.is_some_and(|p| tree.is_part_of_comment(p)))
        {
            return true;
        }
        if !tree.is_white_space(child) {
            prev_non_ws = Some(child);
        }
    }
    false
}

/// `findWhitespaceAfterPreviousCodeSibling`: the first whitespace leaf after the previous code
/// sibling (`lastChildLeafOrSelf20.nextLeaf { it.isWhiteSpace20 }`).
fn find_whitespace_after(tree: &SyntaxTree, prev_code_sibling: NodeId) -> Option<NodeId> {
    tree.kt_next_leaf_matching(tree.last_leaf(prev_code_sibling), |l| tree.is_white_space(l))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BlankLineBetweenWhenConditionsTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "BlankLineBetweenWhenConditions";

    /// Given a when-statement with single line when-conditions only then do no reformat
    #[test]
    fn given_a_when_statement_with_single_line_when_conditions_only_then_do_no_reformat() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 -> "bar2"
        else -> null
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a when-statement with single line when-conditions only which are separated by a blank line then remove the blank lines
    #[test]
    fn given_a_when_statement_with_single_line_when_conditions_only_which_are_separated_by_a_blan() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"

        BAR2 -> "bar2"

        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 -> "bar2"
        else -> null
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 1, "Unexpected blank lines between when-condition if all when-conditions are single lines"),
            (6, 1, "Unexpected blank lines between when-condition if all when-conditions are single lines"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given when statement with multiline when-condition > Given linebreaks have to be added after when-condition > Given a when-statement with a single line when-condition after a multiline when-condition then add a blank line between the when-conditions
    #[test]
    fn given_linebreaks_have_to_be_added_after_when_condition_given_a_when_statement_with_a_singl() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 ->
            "bar2"
        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"

        BAR2 ->
            "bar2"

        else -> null
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement"),
            (6, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given when statement with multiline when-condition > Given linebreaks have to be added after when-condition > Given a when-statement with a single line when-condition before a multiline when-condition then add a blank line between the when-conditions
    #[test]
    fn given_linebreaks_have_to_be_added_after_when_condition_given_a_when_statement_with_a_singl_2() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 -> "bar2"
        else ->
            null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"

        BAR2 -> "bar2"

        else ->
            null
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement"),
            (5, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given when statement with multiline when-condition > Given linebreaks have to be added after when-condition > Given a when-condition with a single line body on the next line then add blank lines
    #[test]
    fn given_linebreaks_have_to_be_added_after_when_condition_given_a_when_condition_with_a_singl() {
        let code = r#"val foo =
    when (bar) {
        BAR1 ->
            "bar1"
        BAR2 ->
            "bar2"
        else ->
            null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 ->
            "bar1"

        BAR2 ->
            "bar2"

        else ->
            null
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement"),
            (7, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given when statement with multiline when-condition > Given linebreaks have to be added after when-condition > Given a when-condition preceded by a comment and the when-condition needs to be preceded by blank line then add this line before the comment
    #[test]
    fn given_linebreaks_have_to_be_added_after_when_condition_given_a_when_condition_preceded_by() {
        let code = r#"val foo =
    when (bar) {
        BAR -> "bar"
        // Some comment
        else ->
            null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR -> "bar"

        // Some comment
        else ->
            null
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement")]);
        t.assert_formatted(formattedcode);
    }

    /// Given when statement with multiline when-condition > Given linebreaks have to be added after when-condition > Given a simple when-statement in which a when condition is preceded by a comment then add blank lines between the when-conditions
    #[test]
    fn given_linebreaks_have_to_be_added_after_when_condition_given_a_simple_when_statement_in_wh() {
        let code = r#"val foo =
    when (bar) {
        BAR -> "bar"
        // Some comment
        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR -> "bar"

        // Some comment
        else -> null
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 1, "Add a blank line between all when-conditions in case at least one multiline when-condition is found in the statement")]);
        t.assert_formatted(formattedcode);
    }

    /// Given when statement with multiline when-condition > Given no linebreaks may be added after when-condition > Given a when-statement with a single line when-condition after a multiline when-condition then add a blank line between the when-conditions
    #[test]
    fn given_no_linebreaks_may_be_added_after_when_condition_given_a_when_statement_with_a_single() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 ->
            "bar2"
        else -> null
    }"#;
        let t = lint(ID, code).prop("lineBreakAfterWhenEntries", "false");
        t.assert_no_violations();
    }

    /// Given when statement with multiline when-condition > Given no linebreaks may be added after when-condition > Given a when-statement with a single line when-condition before a multiline when-condition then add a blank line between the when-conditions
    #[test]
    fn given_no_linebreaks_may_be_added_after_when_condition_given_a_when_statement_with_a_single_2() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 -> "bar2"
        else ->
            null
    }"#;
        let t = lint(ID, code).prop("lineBreakAfterWhenEntries", "false");
        t.assert_no_violations();
    }

    /// Given when statement with multiline when-condition > Given no linebreaks may be added after when-condition > Given a when-condition preceded by a comment and the when-condition needs to be preceded by blank line then add this line before the comment
    #[test]
    fn given_no_linebreaks_may_be_added_after_when_condition_given_a_when_condition_preceded_by_a() {
        let code = r#"val foo =
    when (bar) {
        BAR -> "bar"
        // Some comment
        else ->
            null
    }"#;
        let t = lint(ID, code).prop("lineBreakAfterWhenEntries", "false");
        t.assert_no_violations();
    }
}
