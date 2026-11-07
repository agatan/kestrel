//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionTypeModifierSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper FunctionTypeModifierSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionTypeModifierSpacing",
            rule_set: RULE_SET,
            description: "Enforce a single whitespace between the modifier list and the function type.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionTypeModifierSpacing { meta: meta.clone() }),
    }
}

struct FunctionTypeModifierSpacing {
    meta: RuleMeta,
}

impl Rule for FunctionTypeModifierSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(MODIFIER_LIST) {
            // `nextCodeSibling20`
            let Some(function_type) = tree.next_code_sibling(node) else { continue };
            if tree.kind(function_type) != FUNCTION_TYPE {
                continue;
            }
            // `isPrecededBySingleSpace`: the previous sibling is a single space.
            let preceded_by_single_space =
                tree.prev_sibling(function_type).is_some_and(|p| tree.is_white_space(p) && tree.node_text(p) == " ");
            if !preceded_by_single_space {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(function_type),
                    "Expected a single space between the modifier list and the function type",
                    || vec![upsert_whitespace_before(tree, function_type, " ")],
                );
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionTypeModifierSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunctionTypeModifierSpacing";

    /// Missing space before the function type > Given no space between the modifier list and the function property type
    #[test]
    fn missing_space_before_the_function_type_given_no_space_between_the_modifier_list_and_the_fu() {
        let code = r#"val foo: suspend() -> Unit = {}"#;
        let formattedcode = r#"val foo: suspend () -> Unit = {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 17, "Expected a single space between the modifier list and the function type")]);
        t.assert_formatted(formattedcode);
    }

    /// Missing space before the function type > Given no space between the modifier list and the function parameter type
    #[test]
    fn missing_space_before_the_function_type_given_no_space_between_the_modifier_list_and_the_fu_2() {
        let code = r#"suspend fun bar(baz: suspend() -> Unit) = baz()"#;
        let formattedcode = r#"suspend fun bar(baz: suspend () -> Unit) = baz()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 29, "Expected a single space between the modifier list and the function type")]);
        t.assert_formatted(formattedcode);
    }

    /// Exactly one space before the function type > Given a single space between the modifier list and the function property type
    #[test]
    fn exactly_one_space_before_the_function_type_given_a_single_space_between_the_modifier_list() {
        let code = r#"val foo: suspend () -> Unit = {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Exactly one space before the function type > Given a single space between the modifier list and the function parameter type
    #[test]
    fn exactly_one_space_before_the_function_type_given_a_single_space_between_the_modifier_list_2() {
        let code = r#"suspend fun bar(baz: suspend () -> Unit) = baz()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Too many spaces before the function type > Given multiple spaces between the modifier list and the function property type
    #[test]
    fn too_many_spaces_before_the_function_type_given_multiple_spaces_between_the_modifier_list_a() {
        let code = r#"val foo: suspend  () -> Unit = {}"#;
        let formattedcode = r#"val foo: suspend () -> Unit = {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 19, "Expected a single space between the modifier list and the function type")]);
        t.assert_formatted(formattedcode);
    }

    /// Too many spaces before the function type > Given multiple spaces between the modifier list and the function parameter type
    #[test]
    fn too_many_spaces_before_the_function_type_given_multiple_spaces_between_the_modifier_list_a_2() {
        let code = r#"suspend fun bar(baz: suspend    () -> Unit) = baz()"#;
        let formattedcode = r#"suspend fun bar(baz: suspend () -> Unit) = baz()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 33, "Expected a single space between the modifier list and the function type")]);
        t.assert_formatted(formattedcode);
    }

    /// Given unexpected newline before the function type > Given unexpected newline between the modifier list and the function property type
    #[test]
    fn given_unexpected_newline_before_the_function_type_given_unexpected_newline_between_the_mod() {
        let code = r#"val foo: suspend
         () -> Unit = {}"#;
        let formattedcode = r#"val foo: suspend () -> Unit = {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 10, "Expected a single space between the modifier list and the function type")]);
        t.assert_formatted(formattedcode);
    }

    /// Given unexpected newline before the function type > Given unexpected newline between the modifier list and the function parameter type
    #[test]
    fn given_unexpected_newline_before_the_function_type_given_unexpected_newline_between_the_mod_2() {
        let code = r#"suspend fun bar(
    baz: suspend
         () -> Unit
) = baz()"#;
        let formattedcode = r#"suspend fun bar(
    baz: suspend () -> Unit
) = baz()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 10, "Expected a single space between the modifier list and the function type")]);
        t.assert_formatted(formattedcode);
    }
}
