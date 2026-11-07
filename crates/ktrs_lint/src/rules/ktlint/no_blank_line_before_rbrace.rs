//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoBlankLineBeforeRbraceRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoBlankLineBeforeRbrace.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoBlankLineBeforeRbrace",
            rule_set: RULE_SET,
            description: "Detects blank lines before rbraces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoBlankLineBeforeRbrace { meta: meta.clone() }),
    }
}

struct NoBlankLineBeforeRbrace {
    meta: RuleMeta,
}

impl Rule for NoBlankLineBeforeRbrace {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `node.isWhiteSpaceWithNewline20 && node.nextLeaf?.elementType == RBRACE`: visited from the RBRACE side;
        // `prevLeaf` and `nextLeaf` both skip zero-length leaves, so the relation is symmetric.
        for &rbrace in ctx.nodes(RBRACE) {
            let Some(node) = tree.kt_prev_leaf(rbrace).filter(|p| tree.is_white_space_with_newline(*p)) else {
                continue;
            };
            let text = tree.node_text(node);
            let split: Vec<&str> = text.split('\n').collect();
            if split.len() > 2 {
                let offset = tree.start(node) + (split[0].len() + split[1].len() + 1) as u32;
                let first = split[0];
                let last = split[split.len() - 1];
                emit_with_fix(ctx, node, offset, "Unexpected blank line(s) before \"}\"", || {
                    vec![replace(tree, node, format!("{first}\n{last}"))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoBlankLineBeforeRbraceRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoBlankLineBeforeRbrace";

    /// Given some nested functions with empty line before closing brace then do return lint errors
    #[test]
    fn given_some_nested_functions_with_empty_line_before_closing_brace_then_do_return_lint_error() {
        let code = r#"fun main() {
    fun a() {

    }
    fun b()

}"#;
        let formattedcode = r#"fun main() {
    fun a() {
    }
    fun b()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 1, "Unexpected blank line(s) before \"}\""),
            (6, 1, "Unexpected blank line(s) before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some class with empty line before closing brace then do return lint errors
    #[test]
    fn given_some_class_with_empty_line_before_closing_brace_then_do_return_lint_errors() {
        let code = r#"class A {

}"#;
        let formattedcode = r#"class A {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Unexpected blank line(s) before \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some string containing an empty line before a right brace then do not return a lint error
    #[test]
    fn given_some_string_containing_an_empty_line_before_a_right_brace_then_do_not_return_a_lint() {
        let code = r#"fun main() {
    println(
        """

        }
        """
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
