//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionTypeReferenceSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper FunctionTypeReferenceSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionTypeReferenceSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing before and after the angle brackets of a type argument list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionTypeReferenceSpacing { meta: meta.clone() }),
    }
}

struct FunctionTypeReferenceSpacing {
    meta: RuleMeta,
}

impl Rule for FunctionTypeReferenceSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FUN) {
            // `findFunctionReceiverTypeReference`: a TYPE_REFERENCE child before the VALUE_PARAMETER_LIST.
            let Some(type_reference) = tree
                .children(node)
                .take_while(|c| tree.kind(*c) != VALUE_PARAMETER_LIST)
                .find(|c| tree.kind(*c) == TYPE_REFERENCE)
            else {
                continue;
            };
            if let Some(nullable_type) = tree.first_child(type_reference).filter(|c| tree.kind(*c) == NULLABLE_TYPE) {
                if let Some(first) = tree.first_child(nullable_type) {
                    visit_nodes_until_start_of_value_parameter_list(ctx, node, first);
                }
            }
            // `typeReference.elementType != NULLABLE_TYPE` always holds for a TYPE_REFERENCE.
            visit_nodes_until_start_of_value_parameter_list(ctx, node, type_reference);
        }
    }
}

/// Reports every non-empty whitespace sibling from `start` up to the value parameter list.
fn visit_nodes_until_start_of_value_parameter_list(ctx: &mut FileContext<'_>, fun: NodeId, start: NodeId) {
    let tree = ctx.tree;
    let mut current = Some(start);
    while let Some(c) = current.filter(|c| tree.kind(*c) != VALUE_PARAMETER_LIST) {
        if tree.is_white_space(c) && tree.text_len(c) > 0 {
            emit_with_fix(ctx, fun, tree.start(c), "Unexpected whitespace", || vec![remove(tree, c)]);
        }
        current = tree.next_sibling(c);
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionTypeReferenceSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunctionTypeReferenceSpacing";

    /// Given a function signature with whitespace after a non nullable type reference of an extension function then remove this whitespace
    #[test]
    fn given_a_function_signature_with_whitespace_after_a_non_nullable_type_reference_of_an_exten() {
        let code = r#"fun String .foo1() = "some-result"
fun String
    .foo2() = "some-result""#;
        let formattedcode = r#"fun String.foo1() = "some-result"
fun String.foo2() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "Unexpected whitespace"), (2, 11, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with whitespace in a nullable type reference of an extension function
    #[test]
    fn given_a_function_signature_with_whitespace_in_a_nullable_type_reference_of_an_extension_fu() {
        let code = r#"fun String ?.foo1() = "some-result"
fun String
    ?.foo2() = "some-result""#;
        let formattedcode = r#"fun String?.foo1() = "some-result"
fun String?.foo2() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "Unexpected whitespace"), (2, 11, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature with whitespace after a nullable type reference of an extension function
    #[test]
    fn given_a_function_signature_with_whitespace_after_a_nullable_type_reference_of_an_extension() {
        let code = r#"fun String? .foo1() = "some-result"
fun String?
    .foo2() = "some-result""#;
        let formattedcode = r#"fun String?.foo1() = "some-result"
fun String?.foo2() = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 12, "Unexpected whitespace"), (2, 12, "Unexpected whitespace")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function signature without a type reference before the function name then do not change the signature
    #[test]
    fn given_a_function_signature_without_a_type_reference_before_the_function_name_then_do_not_c() {
        let code = r#"fun foo1() = "some-result""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1440 - Given an anonymous function without receiver type then do not reformat
    #[test]
    fn issue_1440_given_an_anonymous_function_without_receiver_type_then_do_not_reformat() {
        let code = r#"val anonymousFunction = fun(foo: Boolean): String? = if (foo) "Test string" else null"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an anonymous function with receiver type then do not reformat
    #[test]
    fn given_an_anonymous_function_with_receiver_type_then_do_not_reformat() {
        let code = r#"val anonymousFunction = fun Boolean.(): String? = if (this) "Test string" else null"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an anonymous function with receiver type followed by an unexpected space then do reformat
    #[test]
    fn given_an_anonymous_function_with_receiver_type_followed_by_an_unexpected_space_then_do_ref() {
        let code = r#"val anonymousFunction = fun Boolean ? . (): String? = this?.let { "Test string" }"#;
        let formattedcode = r#"val anonymousFunction = fun Boolean?.(): String? = this?.let { "Test string" }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 36, "Unexpected whitespace"),
            (1, 38, "Unexpected whitespace"),
            (1, 40, "Unexpected whitespace"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
