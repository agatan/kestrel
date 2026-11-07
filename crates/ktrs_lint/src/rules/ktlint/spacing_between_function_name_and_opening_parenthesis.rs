//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingBetweenFunctionNameAndOpeningParenthesisRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingBetweenFunctionNameAndOpeningParenthesis.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingBetweenFunctionNameAndOpeningParenthesis",
            rule_set: RULE_SET,
            description: "Ensure consistent spacing between function name and opening parenthesis.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| {
            Box::new(SpacingBetweenFunctionNameAndOpeningParenthesis { meta: meta.clone() })
        },
    }
}

struct SpacingBetweenFunctionNameAndOpeningParenthesis {
    meta: RuleMeta,
}

impl Rule for SpacingBetweenFunctionNameAndOpeningParenthesis {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FUN) {
            let Some(ws) = tree.find_child(node, IDENTIFIER).and_then(|id| tree.next_sibling(id)) else { continue };
            if tree.is_white_space(ws) {
                emit_with_fix(ctx, node, tree.start(ws), "Unexpected whitespace", || vec![remove(tree, ws)]);
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingBetweenFunctionNameAndOpeningParenthesisRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingBetweenFunctionNameAndOpeningParenthesis";

    /// Given a function signature without whitespace between function name and opening parenthesis then do not reformat
    #[test]
    fn given_a_function_signature_without_whitespace_between_function_name_and_opening_parenthesi() {
        let code = r#"fun foo() = "foo""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function signature with one or more spaces between function name and opening parenthesis then do not reformat
    #[test]
    fn given_a_function_signature_with_one_or_more_spaces_between_function_name_and_opening_paren() {
        let code = r#"fun foo () = "foo""#;
        let formattedcode = r#"fun foo() = "foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 8, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with one or more new lines between function name and opening parenthesis then do not reformat
    #[test]
    fn given_a_function_signature_with_one_or_more_new_lines_between_function_name_and_opening_pa() {
        let code = r#"fun foo
() = "foo""#;
        let formattedcode = r#"fun foo() = "foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 8, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }
}
