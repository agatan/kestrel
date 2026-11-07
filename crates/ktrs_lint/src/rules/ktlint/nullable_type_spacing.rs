//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NullableTypeSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NullableTypeSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NullableTypeSpacing",
            rule_set: RULE_SET,
            description: "Ensure no spaces in nullable type.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NullableTypeSpacing { meta: meta.clone() }),
    }
}

struct NullableTypeSpacing {
    meta: RuleMeta,
}

impl Rule for NullableTypeSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(QUEST) {
            if let Some(ws) = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space(*p)) {
                emit_with_fix(ctx, node, tree.start(ws), "Unexpected whitespace", || vec![remove(tree, ws)]);
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NullableTypeSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NullableTypeSpacing";

    /// Given a simple nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_simple_nullable_type_with_a_space_before_the_quest_then_remove_this_space() {
        let code = r#"val foo : String ? = null"#;
        let formattedcode = r#"val foo : String? = null"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 17, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a non-nullable list of a nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_non_nullable_list_of_a_nullable_type_with_a_space_before_the_quest_then_remove_thi() {
        let code = r#"val foo : List<String ?> = listOf(null)"#;
        let formattedcode = r#"val foo : List<String?> = listOf(null)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 22, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a nullable list of a non-nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_nullable_list_of_a_non_nullable_type_with_a_space_before_the_quest_then_remove_thi() {
        let code = r#"val foo : List<String> ? = null"#;
        let formattedcode = r#"val foo : List<String>? = null"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 23, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type receiver of nullable simple type with a space before the quest then remove this space
    #[test]
    fn given_a_type_receiver_of_nullable_simple_type_with_a_space_before_the_quest_then_remove_th() {
        let code = r#"fun String ?.foo() = "some-result""#;
        let formattedcode = r#"fun String?.foo() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type receiver of a non-nullable list of a nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_type_receiver_of_a_non_nullable_list_of_a_nullable_type_with_a_space_before_the_qu() {
        let code = r#"fun List<String ?>.foo() = "some-result""#;
        let formattedcode = r#"fun List<String?>.foo() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 16, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a parameter of a nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_parameter_of_a_nullable_type_with_a_space_before_the_quest_then_remove_this_space() {
        let code = r#"fun foo(string: String ?) = "some-result""#;
        let formattedcode = r#"fun foo(string: String?) = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 23, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a parameter of a list of a nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_parameter_of_a_list_of_a_nullable_type_with_a_space_before_the_quest_then_remove_t() {
        let code = r#"fun foo(string: List<String ?>) = "some-result""#;
        let formattedcode = r#"fun foo(string: List<String?>) = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 28, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a nullable function return type with a space before the quest then remove this space
    #[test]
    fn given_a_nullable_function_return_type_with_a_space_before_the_quest_then_remove_this_space() {
        let code = r#"fun foo(): String ? = "some-result""#;
        let formattedcode = r#"fun foo(): String? = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 18, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a return type of a non-nullable list of a nullable type with a space before the quest then remove this space
    #[test]
    fn given_a_return_type_of_a_non_nullable_list_of_a_nullable_type_with_a_space_before_the_ques() {
        let code = r#"fun foo(): List<String ?> = listOf("some-result", null)"#;
        let formattedcode = r#"fun foo(): List<String?> = listOf("some-result", null)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 23, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a return type of a nullable list with a space before the quest then remove this space
    #[test]
    fn given_a_return_type_of_a_nullable_list_with_a_space_before_the_quest_then_remove_this_spac() {
        let code = r#"fun foo(): List<String> ? = null"#;
        let formattedcode = r#"fun foo(): List<String>? = null"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 24, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }
}
