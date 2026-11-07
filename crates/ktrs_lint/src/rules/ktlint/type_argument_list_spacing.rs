//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeArgumentListSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Settings from detekt-rules-ktlint-wrapper TypeArgumentListSpacing.kt (detekt contributors;
//! Apache License 2.0): `indentSize` (and the rule set's `indentStyle`).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, remove, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeArgumentListSpacing",
            rule_set: RULE_SET,
            description: "Reports spaces in the type reference before a function.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(TypeArgumentListSpacing { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct TypeArgumentListSpacing {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

/// `noWhitespaceExpected(node)` (whitespace leaves are never empty).
fn no_whitespace_expected(ctx: &mut FileContext<'_>, visited: NodeId, ws: NodeId) {
    let tree = ctx.tree;
    if tree.text_len(ws) != 0 {
        emit_with_fix(ctx, visited, tree.start(ws), "No whitespace expected at this position", || vec![remove(tree, ws)]);
    }
}

/// `isPartOfCallExpressionFollowedByLambda()`: the closest CALL_EXPRESSION ancestor has a lambda
/// argument.
fn is_part_of_call_expression_followed_by_lambda(ctx: &FileContext<'_>, node: NodeId) -> bool {
    let tree = ctx.tree;
    tree.ancestor_of_kind(node, CALL_EXPRESSION).is_some_and(|c| tree.find_child(c, LAMBDA_ARGUMENT).is_some())
}

impl TypeArgumentListSpacing {
    fn visit_function_declaration(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // No whitespace expected before type argument list of function call
        //    val list = listOf <String>()
        if let Some(ws) = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space(*p)) {
            no_whitespace_expected(ctx, node, ws);
        }

        // No whitespace expected after type argument list of function call
        //    val list = listOf<String> ()
        // unless it is part of a type reference (`fun foo(): List<Foo> { ... }`) or of a call
        // expression followed by a lambda (`bar<Foo> { ... }`).
        if tree.is_part_of(node, TYPE_REFERENCE) || is_part_of_call_expression_followed_by_lambda(ctx, node) {
            return;
        }
        if let Some(ws) = tree.last_child(node).and_then(|l| tree.kt_next_leaf(l)).filter(|n| tree.is_white_space(*n)) {
            no_whitespace_expected(ctx, node, ws);
        }
    }

    fn visit_inside_type_argument_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let multiline = tree.text_contains(node, '\n');
        // `childIndentOf(node)`; the sibling indent of the single line case is never used.
        let expected_indent = multiline.then(|| self.indent_config.child_indent_of(tree, node));

        if let Some(next_sibling) = tree.find_child(node, LT).and_then(|lt| tree.next_sibling(lt)) {
            match &expected_indent {
                Some(expected) => {
                    // A whitespace with a wrong indent is left to the indentation rule.
                    if tree.node_text(next_sibling) != expected && tree.is_white_space_without_newline(next_sibling) {
                        emit_with_fix(ctx, node, tree.start(next_sibling), "Expected newline", || {
                            vec![upsert_whitespace_after(tree, next_sibling, expected.clone())]
                        });
                    }
                }
                // Disallow `val list = listOf< String>()`
                None if tree.is_white_space(next_sibling) => no_whitespace_expected(ctx, node, next_sibling),
                None => {}
            }
        }

        if let Some(prev_sibling) = tree.find_child(node, GT).and_then(|gt| tree.prev_sibling(gt)) {
            match &expected_indent {
                Some(expected) => {
                    if tree.node_text(prev_sibling) != expected && tree.is_white_space_without_newline(prev_sibling) {
                        emit_with_fix(ctx, node, tree.start(prev_sibling), "Expected newline", || {
                            vec![upsert_whitespace_before(tree, prev_sibling, expected.clone())]
                        });
                    }
                }
                // Disallow `val list = listOf<String >()`
                None if tree.is_white_space(prev_sibling) => no_whitespace_expected(ctx, node, prev_sibling),
                None => {}
            }
        }
    }
}

impl Rule for TypeArgumentListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(TYPE_ARGUMENT_LIST) {
            self.visit_function_declaration(ctx, node);
            self.visit_inside_type_argument_list(ctx, node);
        }
        // SUPER_TYPE_LIST has no LT/GT children, so only `super<Foo>` is relevant here.
        for &node in ctx.nodes(SUPER_EXPRESSION) {
            self.visit_inside_type_argument_list(ctx, node);
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeArgumentListSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "TypeArgumentListSpacing";

    /// Given a type argument list, containing unexpected spaces, in a function call then remove the redundant spaces
    #[test]
    fn given_a_type_argument_list_containing_unexpected_spaces_in_a_function_call_then_remove_the() {
        let code = r#"val res = ArrayList < LintError > ()"#;
        let formattedcode = r#"val res = ArrayList<LintError>()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 20, "No whitespace expected at this position"),
            (1, 22, "No whitespace expected at this position"),
            (1, 32, "No whitespace expected at this position"),
            (1, 34, "No whitespace expected at this position"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type argument list, containing unexpected spaces, in a super type call then remove the redundant spaces
    #[test]
    fn given_a_type_argument_list_containing_unexpected_spaces_in_a_super_type_call_then_remove_t() {
        let code = r#"class B<T> : A< T >() {
    override fun x() = super< A >.x()
}"#;
        let formattedcode = r#"class B<T> : A<T>() {
    override fun x() = super<A>.x()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 16, "No whitespace expected at this position"),
            (1, 18, "No whitespace expected at this position"),
            (2, 30, "No whitespace expected at this position"),
            (2, 32, "No whitespace expected at this position"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type argument list inside a type reference then allow space after the argument list
    #[test]
    fn given_a_type_argument_list_inside_a_type_reference_then_allow_space_after_the_argument_lis() {
        let code = r#"fun foo(): List<RuleSet> { }
var bar: List<Bar> = emptyList()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a call expression with lambda then allow the space after the type argument list
    #[test]
    fn given_a_call_expression_with_lambda_then_allow_the_space_after_the_type_argument_list() {
        let code = r#"val foo = compareBy<Foo> { foo -> foo.x() }
    .thenBy { 99 }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an multiline type argument list then do not report a violation
    #[test]
    fn given_an_multiline_type_argument_list_then_do_not_report_a_violation() {
        let code = r#"class Foo {
    val list1: List<
        @Serializable(MultiplyingIntSerializer::class)
        Int,
        >
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2299 - Given a correctly indented multiline type argument list then do not report violations
    #[test]
    fn issue_2299_given_a_correctly_indented_multiline_type_argument_list_then_do_not_report_viol() {
        let code = r#"class FooBar(
    foo: String,
    bar: Int,
) : Baz<
        String,
        Int,
    >(
        foo,
        bar,
    )"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
