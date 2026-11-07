//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TryCatchFinallySpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper
//! TryCatchFinallySpacing.kt (detekt contributors; Apache License 2.0).
//!
//! ktlint only runs this rule by default for the `ktlint_official` code style
//! (`Rule.OfficialCodeStyle`); the detekt wrapper runs it whenever it is active, for any code style.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, emit_with_fix, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TryCatchFinallySpacing",
            rule_set: RULE_SET,
            description: "Enforce consistent spacing in try-catch-finally blocks.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(TryCatchFinallySpacing { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct TryCatchFinallySpacing {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

fn is_try_catch_finally(tree: &SyntaxTree, node: Option<NodeId>) -> bool {
    node.is_some_and(|n| matches!(tree.kind(n), TRY | CATCH | FINALLY))
}

impl Rule for TryCatchFinallySpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT] {
            for &comment in ctx.nodes(kind) {
                if is_try_catch_finally(tree, tree.parent(comment)) {
                    emit(ctx, comment, tree.start(comment), "No comment expected at this location");
                }
            }
        }
        for &node in ctx.nodes(BLOCK) {
            if is_try_catch_finally(tree, tree.parent(node)) {
                self.visit_block(ctx, node);
            }
        }
        for kind in [CATCH, FINALLY] {
            for &node in ctx.nodes(kind) {
                visit_clause(ctx, node);
            }
        }
    }
}

impl TryCatchFinallySpacing {
    fn visit_block(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let indent_config = &self.indent_config;
        // ktlint asserts (`!!`) that the braces and their non-comment neighbours exist; incomplete
        // blocks of malformed code are skipped.
        let lbrace = tree.find_child(node, LBRACE);
        if let Some(lbrace) = lbrace {
            if let Some(next) = tree.next_sibling_matching(lbrace, |s| !tree.is_part_of_comment(s)) {
                if !tree.node_text(next).starts_with('\n') {
                    emit_with_fix(ctx, node, tree.start(lbrace) + 1, "Expected a newline after '{'", || {
                        vec![upsert_whitespace_after(tree, lbrace, indent_config.sibling_indent_of(tree, node))]
                    });
                }
            }
        }
        if let Some(rbrace) = tree.find_child(node, RBRACE) {
            if let Some(prev) = tree.prev_sibling_matching(rbrace, |s| !tree.is_part_of_comment(s)) {
                if !tree.node_text(prev).starts_with('\n') {
                    emit_with_fix(ctx, node, tree.start(rbrace), "Expected a newline before '}'", || {
                        if Some(prev) == lbrace {
                            // ktlint fixes the `{` first: the whitespace inserted after it already
                            // starts with a newline, so the `}` is left unchanged.
                            Vec::new()
                        } else {
                            vec![upsert_whitespace_before(tree, rbrace, indent_config.parent_indent_of(tree, node))]
                        }
                    });
                }
            }
        }
    }
}

fn visit_clause(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let Some(prev_leaf) = tree.kt_prev_leaf_matching(node, |l| !tree.is_part_of_comment(l)) else { return };
    if tree.node_text(prev_leaf) != " " {
        // `elementType.toString().lowercase()`
        let name = if tree.kind(node) == CATCH { "catch" } else { "finally" };
        emit_with_fix(ctx, node, tree.start(node), format!("A single space is required before '{name}'"), || {
            vec![upsert_whitespace_before(tree, node, " ")]
        });
    }
}


#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TryCatchFinallySpacingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "TryCatchFinallySpacing";

/// Given try - catch which is formatted correctly then do not report violation
#[test]
fn given_try_catch_which_is_formatted_correctly_then_do_not_report_violation() {
    let code = r#"val foo = try {
    // do something
} catch (exception: Exception) {
    "catch"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given try - finally which is formatted correctly then do not report violation
#[test]
fn given_try_finally_which_is_formatted_correctly_then_do_not_report_violation() {
    let code = r#"val foo = try {
    // do something
} finally {
    // do something else
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given try - catch - finally which is formatted correctly then do not report violation
#[test]
fn given_try_catch_finally_which_is_formatted_correctly_then_do_not_report_violation() {
    let code = r#"val foo = try {
    // do something
} catch (exception: Exception) {
    "catch"
} finally {
    // do something else
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a catch not preceded by a single space > Given try - catch without whitespace before catch then reformat
#[test]
fn given_a_catch_not_preceded_by_a_single_space_given_try_catch_without_whitespace_before_cat() {
    let formattedcode = r#"val foo = try {
    "try"
} catch (exception: Exception) {
    "catch"
}"#;
    let code = r#"val foo = try {
    "try"
}catch (exception: Exception) {
    "catch"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(3, 2, "A single space is required before 'catch'")]);
    t.assert_formatted(formattedcode);
}

/// Given a catch not preceded by a single space > Given try - catch with multiple spaces before catch then reformat
#[test]
fn given_a_catch_not_preceded_by_a_single_space_given_try_catch_with_multiple_spaces_before_c() {
    let formattedcode = r#"val foo = try {
    "try"
} catch (exception: Exception) {
    "catch"
}"#;
    let code = r#"val foo = try {
    "try"
}  catch (exception: Exception) {
    "catch"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(3, 4, "A single space is required before 'catch'")]);
    t.assert_formatted(formattedcode);
}

/// Given a catch not preceded by a single space > Given try - catch with newline before catch then reformat
#[test]
fn given_a_catch_not_preceded_by_a_single_space_given_try_catch_with_newline_before_catch_the() {
    let formattedcode = r#"val foo = try {
    "try"
} catch (exception: Exception) {
    "catch"
}"#;
    let code = r#"val foo = try {
    "try"
}
catch (exception: Exception) {
    "catch"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(4, 1, "A single space is required before 'catch'")]);
    t.assert_formatted(formattedcode);
}

/// Given a catch not preceded by a single space > Given try - catch on single line then reformat
#[test]
fn given_a_catch_not_preceded_by_a_single_space_given_try_catch_on_single_line_then_reformat() {
    let formattedcode = r#"val foo = try {
    "try"
} catch (exception: Exception) {
    "catch"
}"#;
    let code = r#"val foo = try { "try" } catch (exception: Exception) { "catch" }"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (1, 16, "Expected a newline after '{'"),
        (1, 23, "Expected a newline before '}'"),
        (1, 55, "Expected a newline after '{'"),
        (1, 64, "Expected a newline before '}'"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a finally not preceded by a single space > Given try - finally without whitespace before finally then reformat
#[test]
fn given_a_finally_not_preceded_by_a_single_space_given_try_finally_without_whitespace_before() {
    let formattedcode = r#"val foo = try {
    "try"
} finally {
    "finally"
}"#;
    let code = r#"val foo = try {
    "try"
}finally {
    "finally"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(3, 2, "A single space is required before 'finally'")]);
    t.assert_formatted(formattedcode);
}

/// Given a finally not preceded by a single space > Given try - finally with multiple spaces before finally then reformat
#[test]
fn given_a_finally_not_preceded_by_a_single_space_given_try_finally_with_multiple_spaces_befo() {
    let formattedcode = r#"val foo = try {
    "try"
} finally {
    "finally"
}"#;
    let code = r#"val foo = try {
    "try"
}  finally {
    "finally"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(3, 4, "A single space is required before 'finally'")]);
    t.assert_formatted(formattedcode);
}

/// Given a finally not preceded by a single space > Given try - finally with newline before finally then reformat
#[test]
fn given_a_finally_not_preceded_by_a_single_space_given_try_finally_with_newline_before_final() {
    let formattedcode = r#"val foo = try {
    "try"
} finally {
    "finally"
}"#;
    let code = r#"val foo = try {
    "try"
}
finally {
    "finally"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(4, 1, "A single space is required before 'finally'")]);
    t.assert_formatted(formattedcode);
}

/// Given a finally not preceded by a single space > Given try - finally on single line then reformat
#[test]
fn given_a_finally_not_preceded_by_a_single_space_given_try_finally_on_single_line_then_refor() {
    let formattedcode = r#"val foo = try {
    "try"
} finally {
    "finally"
}"#;
    let code = r#"val foo = try { "try" } finally { "finally" }"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (1, 16, "Expected a newline after '{'"),
        (1, 23, "Expected a newline before '}'"),
        (1, 34, "Expected a newline after '{'"),
        (1, 45, "Expected a newline before '}'"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2427 - Given a try-catch with a comment at an unexpected location
#[test]
fn issue_2427_given_a_try_catch_with_a_comment_at_an_unexpected_location() {
    let code = r#"fun foo() {
    try {
        trySomething()
    } // Unexpected comment
    catch (e: IOException) {
        catchSomething()
    } // Unexpected comment
    finally {
        finallySomething()
    }
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 7, "No comment expected at this location"),
        (5, 5, "A single space is required before 'catch'"),
        (7, 7, "No comment expected at this location"),
        (8, 5, "A single space is required before 'finally'"),
    ]);
}

}
