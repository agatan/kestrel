//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionStartOfBodySpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper FunctionStartOfBodySpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, upsert_whitespace_after, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionStartOfBodySpacing",
            rule_set: RULE_SET,
            description: "Check for consistent spacing before start of function body.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionStartOfBodySpacing { meta: meta.clone() }),
    }
}

struct FunctionStartOfBodySpacing {
    meta: RuleMeta,
}

impl Rule for FunctionStartOfBodySpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FUN) {
            if let Some(eq) = tree.find_child(node, EQ) {
                // fixWhiteSpaceBeforeAssignmentOfBodyExpression
                match tree.kt_prev_leaf(eq).filter(|l| tree.kind(*l) == WHITE_SPACE) {
                    None => emit_with_fix(
                        ctx,
                        node,
                        tree.start(eq),
                        "Expected a single white space before assignment of expression body",
                        || vec![upsert_whitespace_before(tree, eq, " ")],
                    ),
                    Some(ws) if tree.node_text(ws) != " " => {
                        emit_with_fix(ctx, node, tree.start(ws), "Unexpected whitespace", || {
                            vec![upsert_whitespace_before(tree, eq, " ")]
                        })
                    }
                    Some(_) => {}
                }
                // fixWhiteSpaceBetweenAssignmentAndBodyExpression
                let ws_after = tree.kt_next_leaf(eq).filter(|l| tree.kind(*l) == WHITE_SPACE);
                let ok = ws_after.is_some_and(|ws| tree.node_text(ws) == " " || tree.is_white_space_with_newline(ws));
                if !ok {
                    emit_with_fix(
                        ctx,
                        node,
                        tree.start(eq),
                        "Expected a single white space between assignment and expression body on same line",
                        || vec![upsert_whitespace_after(tree, eq, " ")],
                    );
                }
            }
            // visitFunctionFollowedByBodyBlock
            if let Some(block) = tree.find_child(node, BLOCK) {
                let ws = tree.kt_prev_leaf(block).filter(|l| tree.kind(*l) == WHITE_SPACE);
                if !ws.is_some_and(|ws| tree.node_text(ws) == " ") {
                    // Fix: `block.firstChildNode.prevLeaf?.upsertWhitespaceAfterMe(" ")`.
                    emit_with_fix(
                        ctx,
                        node,
                        tree.start(block),
                        "Expected a single white space before start of function body",
                        || match tree.kt_prev_leaf(block) {
                            Some(prev) => vec![upsert_whitespace_after(tree, prev, " ")],
                            None => Vec::new(),
                        },
                    );
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionStartOfBodySpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunctionStartOfBodySpacing";

    /// Given a function signature followed by an expression body > Given that the signature contains required spacing then do not reformat
    #[test]
    fn given_a_function_signature_followed_by_an_expression_body_given_that_the_signature_contain() {
        let code = r#"fun foo() = "some-result"
fun bar(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function signature followed by an expression body > Given the spacing before the equality sign > Given that no space is found before the equals sign then reformat
    #[test]
    fn given_the_spacing_before_the_equality_sign_given_that_no_space_is_found_before_the_equals() {
        let code = r#"fun foo()= "some-result"
fun bar(): String= "some-result""#;
        let formattedcode = r#"fun foo() = "some-result"
fun bar(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 10, "Expected a single white space before assignment of expression body"),
            (2, 18, "Expected a single white space before assignment of expression body"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by an expression body > Given the spacing before the equality sign > Given that multiple spaces are found before the equals sign then reformat
    #[test]
    fn given_the_spacing_before_the_equality_sign_given_that_multiple_spaces_are_found_before_the() {
        let code = r#"fun foo()  = "some-result"
fun bar(): String  = "some-result""#;
        let formattedcode = r#"fun foo() = "some-result"
fun bar(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Unexpected whitespace"), (2, 18, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by an expression body > Given the spacing before the equality sign > Given that newline is found before the equals sign then reformat
    #[test]
    fn given_the_spacing_before_the_equality_sign_given_that_newline_is_found_before_the_equals_s() {
        let code = r#"fun foo()
    = "some-result"
fun bar(): String
    = "some-result""#;
        let formattedcode = r#"fun foo() = "some-result"
fun bar(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Unexpected whitespace"), (3, 18, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by an expression body > Given the spacing after the equality sign > Given that no space is found between the equals sign and expression body on the same line then reformat
    #[test]
    fn given_the_spacing_after_the_equality_sign_given_that_no_space_is_found_between_the_equals() {
        let code = r#"fun foo() ="some-result"
fun bar(): String ="some-result""#;
        let formattedcode = r#"fun foo() = "some-result"
fun bar(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected a single white space between assignment and expression body on same line"),
            (2, 19, "Expected a single white space between assignment and expression body on same line"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by an expression body > Given the spacing after the equality sign > Given that multiple space are found between the equals sign and expression body on the same line then reformat
    #[test]
    fn given_the_spacing_after_the_equality_sign_given_that_multiple_space_are_found_between_the() {
        let code = r#"fun foo() =  "some-result"
fun bar(): String =  "some-result""#;
        let formattedcode = r#"fun foo() = "some-result"
fun bar(): String = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected a single white space between assignment and expression body on same line"),
            (2, 19, "Expected a single white space between assignment and expression body on same line"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by an expression body > Given the spacing after the equality sign > Given that a newline is found between the equals sign and expression body then do not reformat
    #[test]
    fn given_the_spacing_after_the_equality_sign_given_that_a_newline_is_found_between_the_equals() {
        let code = r#"fun foo() =
    "some-result"
fun bar(): String =
    "some-result""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function signature followed by a body block > Given that the signature contains required spacing then do not reformat
    #[test]
    fn given_a_function_signature_followed_by_a_body_block_given_that_the_signature_contains_requ() {
        let code = r#"fun foo() {
    // do something
}
fun bar(): String {
    return "some-result"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function signature followed by a body block > Given that no space is found before the body block then reformat
    #[test]
    fn given_a_function_signature_followed_by_a_body_block_given_that_no_space_is_found_before_th() {
        let code = r#"fun foo(){
    // do something
}
fun bar(): String{
    return "some-result"
}"#;
        let formattedcode = r#"fun foo() {
    // do something
}
fun bar(): String {
    return "some-result"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 10, "Expected a single white space before start of function body"),
            (4, 18, "Expected a single white space before start of function body"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by a body block > Given that multiple spaces are found before the body block then reformat
    #[test]
    fn given_a_function_signature_followed_by_a_body_block_given_that_multiple_spaces_are_found_b() {
        let code = r#"fun foo()  {
    // do something
}
fun bar(): String  {
    return "some-result"
}"#;
        let formattedcode = r#"fun foo() {
    // do something
}
fun bar(): String {
    return "some-result"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 12, "Expected a single white space before start of function body"),
            (4, 20, "Expected a single white space before start of function body"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature followed by a body block > Given that newline is found before the body block then reformat
    #[test]
    fn given_a_function_signature_followed_by_a_body_block_given_that_newline_is_found_before_the() {
        let code = r#"fun foo()
{
    // do something
}
fun bar(): String
{
    return "some-result"
}"#;
        let formattedcode = r#"fun foo() {
    // do something
}
fun bar(): String {
    return "some-result"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 1, "Expected a single white space before start of function body"),
            (6, 1, "Expected a single white space before start of function body"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
