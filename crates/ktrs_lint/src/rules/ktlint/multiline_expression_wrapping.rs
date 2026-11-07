//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MultilineExpressionWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper MultilineExpressionWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultilineExpressionWrapping",
            rule_set: RULE_SET,
            description: "Multiline expression on the right hand side of an expression must start on a separate line.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(MultilineExpressionWrapping {
                meta: meta.clone(),
                indent_config: IndentConfig::from_config(config),
                // FUNCTION_BODY_EXPRESSION_WRAPPING_PROPERTY (`default`, `multiline`, `always`).
                body_wrapping_default: config.str_or("functionBodyExpressionWrapping", "multiline").to_ascii_lowercase() == "default",
            })
        },
    }
}

struct MultilineExpressionWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    body_wrapping_default: bool,
}

/// `CHAINABLE_EXPRESSION`
const CHAINABLE_EXPRESSION: &[SyntaxKind] = &[
    ARRAY_ACCESS_EXPRESSION,
    BINARY_WITH_TYPE,
    CALL_EXPRESSION,
    DOT_QUALIFIED_EXPRESSION,
    IF,
    IS_EXPRESSION,
    OBJECT_LITERAL,
    PREFIX_EXPRESSION,
    POSTFIX_EXPRESSION,
    REFERENCE_EXPRESSION,
    SAFE_ACCESS_EXPRESSION,
    TRY,
    WHEN,
];

impl Rule for MultilineExpressionWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &kind in CHAINABLE_EXPRESSION {
            for &node in ctx.nodes(kind) {
                let parent_chainable = tree.parent(node).is_some_and(|p| CHAINABLE_EXPRESSION.contains(&tree.kind(p)));
                if !is_part_of_spread_operator_expression(tree, node) && (!parent_chainable || is_right_hand_side_of_binary_expression(tree, node)) {
                    self.visit_expression(ctx, node);
                }
            }
        }
        for &node in ctx.nodes(BINARY_EXPRESSION) {
            if !tree.parent(node).is_some_and(|p| tree.kind(p) == BINARY_EXPRESSION) {
                self.visit_expression(ctx, node);
            }
        }
    }
}

impl MultilineExpressionWrapping {
    fn visit_expression(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !contains_whitespace_with_newline(tree, node) || !self.need_to_wrap_multiline_expression(tree, node) {
            return;
        }
        let Some(_prev) = tree.kt_prev_leaf_matching(node, |l| !tree.is_part_of_comment(l)).filter(|l| !tree.is_white_space_with_newline(*l)) else {
            return;
        };
        emit_with_fix(ctx, node, tree.start(node), "A multiline expression should start on a new line", || {
            let indent = self.indent_config.sibling_indent_of(tree, node);
            let mut edits = vec![upsert_whitespace_before(tree, node, indent.clone())];
            let after = tree
                .kt_next_leaf_matching(tree.last_leaf(node), |l| !tree.is_white_space_without_newline(l) && !tree.is_part_of_comment(l))
                .filter(|l| !tree.is_white_space_with_newline(*l));
            if let Some(after) = after {
                let parent_kind = tree.parent(after).map(|p| tree.kind(p));
                if parent_kind == Some(OPERATION_REFERENCE) {
                } else if tree.kind(after) == COMMA && matches!(parent_kind, Some(VALUE_ARGUMENT_LIST | VALUE_PARAMETER_LIST)) {
                    if let Some(next) = tree.kt_next_leaf(after) {
                        edits.push(upsert_whitespace_before(tree, next, indent));
                    }
                } else {
                    edits.push(upsert_whitespace_before(tree, after, indent));
                }
            }
            edits
        });
    }

    fn need_to_wrap_multiline_expression(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        self.is_value_in_an_assignment(tree, node)
            || is_lambda_expression(tree, node)
            || tree.parent(node).is_some_and(|p| tree.kind(p) == VALUE_ARGUMENT)
            || tree.kt_prev_code_leaf(node).is_some_and(|l| tree.kind(l) == ARROW)
    }

    fn is_value_in_an_assignment(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let Some(prev) = tree.prev_code_sibling(node).filter(|p| matches!(tree.kind(*p), EQ | OPERATION_REFERENCE)) else { return false };
        let parent_is_fun = tree.parent(prev).is_some_and(|p| tree.kind(p) == FUN);
        if self.body_wrapping_default && parent_is_fun {
            return false;
        }
        if tree.kind(prev) == OPERATION_REFERENCE && tree.first_child(prev).is_some_and(|f| tree.kind(f) == ELVIS) {
            return false;
        }
        // `closingParenthesisOfFunctionOrNull()?.prevLeaf.isWhiteSpaceWithNewline20`
        let rpar_after_newline = parent_is_fun
            && tree
                .kt_prev_code_leaf(prev)
                .filter(|l| tree.kind(*l) == RPAR)
                .and_then(|r| tree.kt_prev_leaf(r))
                .is_some_and(|l| tree.is_white_space_with_newline(l));
        !rpar_after_newline
    }
}

fn is_part_of_spread_operator_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_prev_code_leaf(node).is_some_and(|l| tree.kind(l) == MUL) && tree.parent(node).is_some_and(|p| tree.kind(p) == VALUE_ARGUMENT)
}

fn is_right_hand_side_of_binary_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).is_some_and(|p| tree.kind(p) == BINARY_EXPRESSION)
        && tree.prev_code_sibling(node).is_some_and(|s| tree.kind(s) == OPERATION_REFERENCE)
}

fn contains_whitespace_with_newline(tree: &SyntaxTree, node: NodeId) -> bool {
    let last = tree.last_leaf(node);
    tree.leaves_forwards_including_self(tree.first_leaf(node))
        .take_while(|l| *l != last)
        .any(|l| tree.is_white_space_with_newline(l) || (tree.kind(l) == REGULAR_STRING_PART && tree.node_text(l).starts_with('\n')))
}

fn is_lambda_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node)
        .filter(|b| tree.kind(*b) == BLOCK && tree.first_child(*b) == Some(node))
        .and_then(|b| tree.parent(b))
        .filter(|f| tree.kind(*f) == FUNCTION_LITERAL)
        .and_then(|f| tree.parent(f))
        .is_some_and(|l| tree.kind(l) == LAMBDA_EXPRESSION)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)]
mod tests {
//! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MultilineExpressionWrappingRuleTest.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust (lint expectations only).
use crate::rules::ktlint::test_support::lint;

const ID: &str = "MultilineExpressionWrapping";

/// Given value argument for a named parameter in a function with a multiline dot qualified expression on the same line as the assignment
#[test]
fn given_value_argument_for_a_named_parameter_in_a_function_with_a_multiline_dot_qualified_ex() {
    let t = lint(ID, r#"val foo = foo(
    parameterName = "The quick brown fox "
        .plus("jumps ")
        .plus("over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (2, 21, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline safe access expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_safe_access_expression_on_the_same_lin() {
    let t = lint(ID, r#"val foo = foo(
    parameterName = theQuickBrownFoxOrNull
        ?.plus("jumps ")
        ?.plus("over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (2, 21, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline combination of a safe access expression and a call expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_combination_of_a_safe_access_expressio() {
    let t = lint(ID, r#"val foo = foo(
    parameterName = theQuickBrownFoxOrNull()
        ?.plus("jumps ")
        ?.plus("over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (2, 21, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline combination of a dot qualified and a safe access expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_combination_of_a_dot_qualified_and_a_s() {
    let t = lint(ID, r#"val foo = foo(
    parameterName = "The quick brown fox "
        .takeIf { it.jumps }
        ?.plus("jumps over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (2, 21, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline call expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_call_expression_on_the_same_line_as_th() {
    let t = lint(ID, r#"val foo = foo(
    parameterName = bar(
        "bar"
    )
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (2, 21, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline binary expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_binary_expression_on_the_same_line_as_() {
    let t = lint(ID, r#"val foo = foo("The quick brown fox " +
    "jumps " +
    "over the lazy dog",
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (1, 15, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline safe access expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_safe_access_expression_on_the_same_lin_2() {
    let t = lint(ID, r#"val foo = foo(theQuickBrownFoxOrNull
    ?.plus("jumps ")
    ?.plus("over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (1, 15, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline combination of a safe access expression and a call expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_combination_of_a_safe_access_expressio_2() {
    let t = lint(ID, r#"val foo = foo(theQuickBrownFoxOrNull()
    ?.plus("jumps ")
    ?.plus("over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (1, 15, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline combination of a dot qualified and a safe access expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_combination_of_a_dot_qualified_and_a_s_2() {
    let t = lint(ID, r#"val foo = foo("The quick brown fox "
    .takeIf { it.jumps }
    ?.plus("jumps over the lazy dog"),
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (1, 15, "A multiline expression should start on a new line")]);
}

/// Given value argument in a function with a multiline call expression on the same line as the assignment
#[test]
fn given_value_argument_in_a_function_with_a_multiline_call_expression_on_the_same_line_as_th_2() {
    let t = lint(ID, r#"val foo = foo(bar(
    "bar"
))"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (1, 15, "A multiline expression should start on a new line")]);
}

/// Given a declaration with parameter having a default value which is a multiline expression then keep trailing comma after the parameter
#[test]
fn given_a_declaration_with_parameter_having_a_default_value_which_is_a_multiline_expression_() {
    let t = lint(ID, r#"fun foo(
    val string: String = barFoo
        .count { it == "bar" },
    val int: Int
)"#);
    t.assert_violations(&[(2, 26, "A multiline expression should start on a new line")]);
}

/// Given a return statement with a multiline expression then do not reformat as it would result in a compilation error
#[test]
fn given_a_return_statement_with_a_multiline_expression_then_do_not_reformat_as_it_would_resu() {
    let t = lint(ID, r#"fun foo() {
    return bar(
        "bar"
    )
}"#);
    t.assert_no_violations();
}

/// Given a function with a multiline body expression
#[test]
fn given_a_function_with_a_multiline_body_expression() {
    let t = lint(ID, r#"fun foo() = bar(
    "bar"
)"#);
    t.assert_violations(&[(1, 13, "A multiline expression should start on a new line")]);
}

/// Given a function with a multiline body expression, and the function signature body expression wrapping is set to 'default' (eg keep first line of expression on same line)
#[test]
fn given_a_function_with_a_multiline_body_expression_and_the_function_signature_body_expressi() {
    let t = lint(ID, r#"fun foo() = bar(
    "bar"
)"#).prop("functionBodyExpressionWrapping", "default");
    t.assert_no_violations();
}

/// Given a function with a multiline signature without a return type but with a multiline expression body starting on same line as closing parenthesis of function
#[test]
fn given_a_function_with_a_multiline_signature_without_a_return_type_but_with_a_multiline_exp() {
    let t = lint(ID, r#"fun foo(
    foobar: String
) = bar(
    foobar
)"#);
    t.assert_no_violations();
}

/// Given a function with a multiline lambda expression containing a binary expression
#[test]
fn given_a_function_with_a_multiline_lambda_expression_containing_a_binary_expression() {
    let t = lint(ID, r#"val string: String
    by lazy { "The quick brown fox " +
                  "jumps " +
                  "over the lazy dog"
    }"#);
    t.assert_violations(&[(2, 15, "A multiline expression should start on a new line")]);
}

/// Given a function with a lambda expression containing a multiline string template
#[test]
fn given_a_function_with_a_lambda_expression_containing_a_multiline_string_template() {
    let t = lint(ID, r#"val string: String
    by lazy { """The quick brown fox
        jumps
        over the lazy dog""".trimIndent()
    }"#);
    t.assert_violations(&[(2, 15, "A multiline expression should start on a new line")]);
}

/// Given a function with a multiline lambda expression
#[test]
fn given_a_function_with_a_multiline_lambda_expression() {
    let t = lint(ID, r#"val string =
    listOf("The quick brown fox", "jumps", "over the lazy dog")
        .map { it
            .lowercase()
            .substringAfter("o")
        }"#);
    t.assert_violations(&[(3, 16, "A multiline expression should start on a new line")]);
}

/// Given a multiline string template in a function parameter to a new line
#[test]
fn given_a_multiline_string_template_in_a_function_parameter_to_a_new_line() {
    let t = lint(ID, r#"fun someFunction() {
    println("""
            The quick brown fox
            jumps over the lazy dog
            """.trimIndent())
}"#);
    t.assert_violations(&[(2, 13, "A multiline expression should start on a new line")]);
}

/// Given a multiline string template after an arrow
#[test]
fn given_a_multiline_string_template_after_an_arrow() {
    let t = lint(ID, r#"fun foo(bar: String) =
    when (bar) {
        "bar bar bar bar bar bar bar bar bar" -> """
            The quick brown fox
            jumps over the lazy dog
            """.trimIndent()
        else -> ""
    }"#);
    t.assert_violations(&[(3, 50, "A multiline expression should start on a new line")]);
}

/// Move a multiline when statement as part of an assignment
#[test]
fn move_a_multiline_when_statement_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo(bar: String) = when (bar) {
    "bar" -> true
    else -> false
}"#);
    t.assert_violations(&[(1, 24, "A multiline expression should start on a new line")]);
}

/// Move a multiline if statement as part of an assignment
#[test]
fn move_a_multiline_if_statement_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo(bar: Boolean) = if (bar) {
    "bar"
} else {
    "foo"
}"#);
    t.assert_violations(&[(1, 25, "A multiline expression should start on a new line")]);
}

/// Move a multiline try catch as part of an assignment
#[test]
fn move_a_multiline_try_catch_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo() = try {
    // do something that might cause an exception
} catch(e: Exception) {
    // handle exception
}"#);
    t.assert_violations(&[(1, 13, "A multiline expression should start on a new line")]);
}

/// Move a multiline is-expression as part of an assignment
#[test]
fn move_a_multiline_is_expression_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo(any: Any) = any is
    Foo"#);
    t.assert_violations(&[(1, 21, "A multiline expression should start on a new line")]);
}

/// Move a multiline binary with type as part of an assignment
#[test]
fn move_a_multiline_binary_with_type_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo(any: Any) = any as
    Foo"#);
    t.assert_violations(&[(1, 21, "A multiline expression should start on a new line")]);
}

/// Move a multiline prefix expression as part of an assignment
#[test]
fn move_a_multiline_prefix_expression_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo(any: Int) = ++
    42"#);
    t.assert_violations(&[(1, 21, "A multiline expression should start on a new line")]);
}

/// Move a multiline array access expression as part of an assignment
#[test]
fn move_a_multiline_array_access_expression_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo(any: Array<String>) = any[
    42
]"#);
    t.assert_violations(&[(1, 31, "A multiline expression should start on a new line")]);
}

/// Move a multiline object literal as part of an assignment
#[test]
fn move_a_multiline_object_literal_as_part_of_an_assignment() {
    let t = lint(ID, r#"fun foo() = object :
    Foo() {}"#);
    t.assert_violations(&[(1, 13, "A multiline expression should start on a new line")]);
}

/// Given a lambda expression with a multiline expression starting on a new line then do not report a violation
#[test]
fn given_a_lambda_expression_with_a_multiline_expression_starting_on_a_new_line_then_do_not_r() {
    let t = lint(ID, r#"val foo =
    listOf("foo")
        .let { bar ->
            if (fooBar > 42) {
                "foo"
            } else {
                "bar"
            }
        }"#);
    t.assert_no_violations();
}

/// Given a multiline expression with an EOL comment on the last line
#[test]
fn given_a_multiline_expression_with_an_eol_comment_on_the_last_line() {
    let t = lint(ID, r#"val foo = bar
    .length() // some-comment

val foobar = "foobar""#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line")]);
}

/// Given an assignment to variable
#[test]
fn given_an_assignment_to_variable() {
    let t = lint(ID, r#"fun foo() {
    var givenCode: String

    givenCode = """
        some text
        """.trimIndent()
}"#);
    t.assert_violations(&[(4, 17, "A multiline expression should start on a new line")]);
}

/// Given a comparison in which the right hand side is a multiline expression
#[test]
fn given_a_comparison_in_which_the_right_hand_side_is_a_multiline_expression() {
    let t = lint(ID, r#"fun foo(bar: String): Boolean {
    return bar != """
        some text
    """.trimIndent()
}"#);
    t.assert_violations(&[(2, 19, "A multiline expression should start on a new line")]);
}

/// Given an elvis operator followed by a multiline expression then do not reformat
#[test]
fn given_an_elvis_operator_followed_by_a_multiline_expression_then_do_not_reformat() {
    let t = lint(ID, r#"fun fooBar(foobar: String?, bar: String) =
    foo
        ?.lowercase()
        ?: bar
            .uppercase()
            .trimIndent()"#);
    t.assert_no_violations();
}

/// Issue 2183 - Given a multiline postfix expression then reformat
#[test]
fn issue_2183_given_a_multiline_postfix_expression_then_reformat() {
    let t = lint(ID, r#"val foobar = foo!!
    .bar()"#);
    t.assert_violations(&[(1, 14, "A multiline expression should start on a new line")]);
}

/// Issue 2188 - Given a multiline prefix expression then reformat but do not wrap after prefix operator
#[test]
fn issue_2188_given_a_multiline_prefix_expression_then_reformat_but_do_not_wrap_after_prefix_() {
    let t = lint(ID, r#"val bar = bar(
    *foo(
        "a",
        "b"
    )
)"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line")]);
}

/// Issue 2286 - 
#[test]
fn issue_2286() {
    let t = lint(ID, r#"val foo = foo() + bar1 {
    "bar1"
} +
bar2 {
    "bar2"
}"#);
    t.assert_violations(&[(1, 11, "A multiline expression should start on a new line"), (1, 19, "A multiline expression should start on a new line")]);
}

// Not converted (cross-rule, parameterized or unsupported constructs):
//   - Issue 2286 - xx  (@Disabled)
}
