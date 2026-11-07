//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundSquareBracketsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundSquareBrackets.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundSquareBrackets",
            rule_set: RULE_SET,
            description: "Reports spaces around square brackets",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundSquareBrackets { meta: meta.clone() }),
    }
}

struct SpacingAroundSquareBrackets {
    meta: RuleMeta,
}

impl Rule for SpacingAroundSquareBrackets {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        // ktlint's `KDOC_MARKDOWN_LINK` exemption (`@see [Foo]`) never applies: KDoc is a single
        // DOC_COMMENT token here, so all LBRACKET/RBRACKET tokens are code.
        for (kind, text) in [(LBRACKET, "["), (RBRACKET, "]")] {
            for &node in ctx.nodes(kind) {
                let tree = ctx.tree;
                let prev_leaf = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space_without_newline(*p));
                let next_leaf = tree.kt_next_leaf(node).filter(|n| tree.is_white_space_without_newline(*n));
                let spacing_before = match tree.parent(node).map(|p| tree.kind(p)) {
                    // Allow `fooBaz = [\n "foo"\n]`, disallow `["foo", "bar" ]`.
                    Some(COLLECTION_LITERAL_EXPRESSION) => kind == RBRACKET && prev_leaf.is_some(),
                    _ => prev_leaf.is_some(),
                };
                // Allow a newline after `[`, disallow `[ "foo", "bar"]`.
                let spacing_after = kind == LBRACKET && next_leaf.is_some();
                let before = prev_leaf.filter(|_| spacing_before);
                let after = next_leaf.filter(|_| spacing_after);
                match (before, after) {
                    (Some(p), Some(n)) => emit_with_fix(ctx, node, tree.start(node), format!("Unexpected spacing around '{text}'"), || {
                        vec![remove(tree, p), remove(tree, n)]
                    }),
                    (Some(p), None) => emit_with_fix(ctx, node, tree.start(p), format!("Unexpected spacing before '{text}'"), || {
                        vec![remove(tree, p)]
                    }),
                    (None, Some(n)) => {
                        emit_with_fix(ctx, node, tree.start(node) + 1, format!("Unexpected spacing after '{text}'"), || {
                            vec![remove(tree, n)]
                        })
                    }
                    (None, None) => {}
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundSquareBracketsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundSquareBrackets";

    /// Given array access expression
    #[test]
    fn given_array_access_expression() {
        let code = r#"val foo = bar[1]"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given array access expression with unexpected spacing before LBRACKET
    #[test]
    fn given_array_access_expression_with_unexpected_spacing_before_lbracket() {
        let code = r#"val foo = bar [1]"#;
        let formattedcode = r#"val foo = bar[1]"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 14, "Unexpected spacing before '['")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a KDoc with white space before LBRACKET then do not emit
    #[test]
    fn given_a_kdoc_with_white_space_before_lbracket_then_do_not_emit() {
        let code = r#"/**
 * @See [Foo] for more information.
 */
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given array access expression with unexpected spacing after LBRACKET
    #[test]
    fn given_array_access_expression_with_unexpected_spacing_after_lbracket() {
        let code = r#"val foo = bar[ 1]"#;
        let formattedcode = r#"val foo = bar[1]"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 15, "Unexpected spacing after '['")]);
        t.assert_formatted(formattedcode);
    }

    /// Given array access expression with unexpected spacing around LBRACKET
    #[test]
    fn given_array_access_expression_with_unexpected_spacing_around_lbracket() {
        let code = r#"val foo = bar [ 1]"#;
        let formattedcode = r#"val foo = bar[1]"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 15, "Unexpected spacing around '['")]);
        t.assert_formatted(formattedcode);
    }

    /// Given array access expression with unexpected spacing before RBRACKET
    #[test]
    fn given_array_access_expression_with_unexpected_spacing_before_rbracket() {
        let code = r#"val foo = bar[1 ]"#;
        let formattedcode = r#"val foo = bar[1]"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 16, "Unexpected spacing before ']'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline array access expression then do not emit
    #[test]
    fn given_a_multiline_array_access_expression_then_do_not_emit() {
        let code = r#"val foo = bar[
    1,
    baz
]"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given array access expression with whitespace after RBRACKET then do not emit
    #[test]
    fn given_array_access_expression_with_whitespace_after_rbracket_then_do_not_emit() {
        let code = r#"val foo1 = bar[1]
val foo2 = bar[1] + bar[2]
val foo3 = bar[1].count()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an annotation with a collection literal expression with whitespaces before around LBRACKET and RBRACKET then do not emit
    #[test]
    fn given_an_annotation_with_a_collection_literal_expression_with_whitespaces_before_around_lb() {
        let code = r#"@Foo(
    fooBar = ["foo", "bar"],
    fooBaz = [
        "foo",
        "baz",
    ],
)
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2675 - array access expression containing a lambda expression
    #[test]
    fn issue_2675_array_access_expression_containing_a_lambda_expression() {
        let code = r#"val foo = bar[ { 123 } ]"#;
        let formattedcode = r#"val foo = bar[{ 123 }]"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 15, "Unexpected spacing after '['"),
            (1, 23, "Unexpected spacing before ']'"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
