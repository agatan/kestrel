//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BinaryExpressionWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper BinaryExpressionWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, max_line_length, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, MAX_LINE_LENGTH_OFF, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BinaryExpressionWrapping",
            rule_set: RULE_SET,
            description: "Wrap binary expression at the operator reference if the binary expression does not fit on the line",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(BinaryExpressionWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config), max_line_length: max_line_length(config) }),
    }
}

struct BinaryExpressionWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for BinaryExpressionWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        if self.max_line_length == MAX_LINE_LENGTH_OFF {
            return;
        }
        // Every check needs a line longer than the maximum; ktlint's line length is measured on a
        // substring of one physical line.
        if !ctx.text().split('\n').any(|l| utf16_len(l) > self.max_line_length) {
            return;
        }
        for &node in ctx.nodes(BINARY_EXPRESSION) {
            self.visit_binary_expression(ctx, node);
        }
    }
}

impl BinaryExpressionWrapping {
    fn line_length_until(&self, tree: &SyntaxTree, node: NodeId, last: Option<NodeId>) -> usize {
        let leaves = tree.leaves_on_line(node);
        let leaves = tree.drop_trailing_eol_comment(&leaves);
        match last {
            None => tree.line_length(leaves),
            Some(last) => {
                let n = leaves.iter().position(|l| tree.kt_prev_leaf(*l) == Some(last)).unwrap_or(leaves.len());
                tree.line_length(&leaves[..n])
            }
        }
    }

    /// `causesMaxLineLengthToBeExceeded()`.
    fn causes_max_line_length_to_be_exceeded(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        self.line_length_until(tree, node, Some(tree.last_leaf(node))) > self.max_line_length
    }

    fn visit_binary_expression(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let parent_kind = tree.parent(node).map(|p| tree.kind(p));
        if matches!(parent_kind, Some(PROPERTY | FUN))
            && tree
                .prev_sibling_matching(node, |s| tree.kind(s) == EQ)
                .is_some_and(|eq| tree.no_newline_in_closed_range(eq, tree.first_leaf(node)))
            && self.max_line_length < self.line_length_until(tree, node, None)
        {
            emit_with_fix(ctx, node, tree.start(node), "Line is exceeding max line length. Break line between assignment and expression", || {
                vec![upsert_whitespace_before(tree, node, self.indent_config.child_indent_of(tree, node))]
            });
        }
        if parent_kind == Some(VALUE_ARGUMENT)
            && !tree.kt_prev_leaf(node).is_some_and(|p| tree.is_white_space_with_newline(p))
            && self.causes_max_line_length_to_be_exceeded(tree, node)
        {
            emit_with_fix(ctx, node, tree.start(node), "Line is exceeding max line length. Break line before expression", || {
                vec![upsert_whitespace_before(tree, node, self.indent_config.child_indent_of(tree, node))]
            });
        }
        if let Some(call) = tree
            .children(node)
            .find(|c| !tree.is_leaf(*c) || !tree.is_code(*c))
            .filter(|c| tree.kind(*c) == CALL_EXPRESSION)
            .filter(|c| self.causes_max_line_length_to_be_exceeded(tree, *c))
        {
            self.visit_call_expression(ctx, node, call);
        }
        let last_child = tree.last_child(node);
        if last_child.is_some_and(|l| self.causes_max_line_length_to_be_exceeded(tree, l)) || self.is_part_of_condition_exceeding_max_line_length(tree, node) {
            if let Some(op) = tree.find_child(node, OPERATION_REFERENCE) {
                self.visit_operation_reference(ctx, node, op);
            }
        }
    }

    fn is_part_of_condition_exceeding_max_line_length(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        tree.parent(node)
            .filter(|p| tree.kind(*p) == CONDITION)
            .and_then(|c| tree.kt_next_leaf_matching(tree.last_leaf(c), |l| tree.is_white_space_with_newline(l)))
            .and_then(|l| tree.kt_prev_leaf(l))
            .is_some_and(|l| self.causes_max_line_length_to_be_exceeded(tree, l))
    }

    fn visit_call_expression(&self, ctx: &mut FileContext<'_>, binary: NodeId, call: NodeId) {
        let tree = ctx.tree;
        let Some(function_literal) = tree
            .find_child(call, LAMBDA_ARGUMENT)
            .and_then(|a| tree.find_child(a, LAMBDA_EXPRESSION))
            .and_then(|l| tree.find_child(l, FUNCTION_LITERAL))
        else {
            return;
        };
        if let Some(lbrace) = tree.find_child(function_literal, LBRACE) {
            emit_with_fix(ctx, binary, tree.start(lbrace) + 1, "Newline expected after '{'", || {
                vec![upsert_whitespace_after(tree, lbrace, self.indent_config.child_indent_of(tree, function_literal))]
            });
        }
        if let Some(rbrace) = tree.find_child(function_literal, RBRACE) {
            emit_with_fix(ctx, binary, tree.start(rbrace), "Newline expected before '}'", || {
                vec![upsert_whitespace_before(tree, rbrace, self.indent_config.sibling_indent_of(tree, binary))]
            });
        }
    }

    fn visit_operation_reference(&self, ctx: &mut FileContext<'_>, binary: NodeId, op: NodeId) {
        let tree = ctx.tree;
        if tree.next_sibling(op).is_some_and(|n| tree.is_white_space_with_newline(n)) {
            return;
        }
        if tree.ancestor_of_kind(op, LONG_STRING_TEMPLATE_ENTRY).is_some() {
            return;
        }
        if tree.first_child(op).is_some_and(|f| tree.kind(f) == ELVIS) {
            if tree.kt_prev_leaf_matching(op, |l| tree.is_white_space(l)).is_some_and(|w| !tree.is_white_space_with_newline(w)) {
                emit_with_fix(ctx, binary, tree.start(op), "Line is exceeding max line length. Break line before '?:'", || {
                    vec![upsert_whitespace_before(tree, op, self.indent_config.child_indent_of(tree, op))]
                });
            }
        } else if let Some(next) = tree.next_sibling(op) {
            let text = tree.node_text(op);
            emit_with_fix(
                ctx,
                binary,
                tree.start(next),
                format!("Line is exceeding max line length. Break line after '{text}' in binary expression"),
                || vec![upsert_whitespace_before(tree, next, self.indent_config.child_indent_of(tree, op))],
            );
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BinaryExpressionWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::LintTest;

/// The ktlint test class adds `MaxLineLengthRule`.
fn lint(id: &'static str, code: &str) -> LintTest {
    crate::rules::ktlint::test_support::lint(id, code).with_max_line_length_rule()
}

const ID: &str = "BinaryExpressionWrapping";

/// Given a property with a binary expression on same line as equals, and it exceeds the max line length then wrap before the expression
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_a_property_with_a_binary_expression_on_same_line_as_equals_and_it_exceeds_the_max_li() {
    let code = r#"// Max line length marker:                               #
val bar = leftHandSideExpression && rightHandSideExpression"#;
    let formattedcode = r#"// Max line length marker:                               #
val bar =
    leftHandSideExpression && rightHandSideExpression"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Line is exceeding max line length. Break line between assignment and expression"),
        (2, 36, "Line is exceeding max line length. Break line after '&&' in binary expression"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a property with a binary expression not on same line as equals, and it exceeds the max line length then wrap the expression at the operator
#[test]
fn given_a_property_with_a_binary_expression_not_on_same_line_as_equals_and_it_exceeds_the_ma() {
    let code = r#"// Max line length marker:                         #
val bar =
    leftHandSideExpression && rightHandSideExpression"#;
    let formattedcode = r#"// Max line length marker:                         #
val bar =
    leftHandSideExpression &&
        rightHandSideExpression"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(3, 30, "Line is exceeding max line length. Break line after '&&' in binary expression")]);
    t.assert_formatted(formattedcode);
}

/// Given a return with a binary expression, and it exceeds the max line length then wrap the expression at the operator
#[test]
fn given_a_return_with_a_binary_expression_and_it_exceeds_the_max_line_length_then_wrap_the_e() {
    let code = r#"// Max line length marker:                                #
fun foo() {
    return leftHandSideExpression && rightHandSideExpression
}"#;
    let formattedcode = r#"// Max line length marker:                                #
fun foo() {
    return leftHandSideExpression &&
        rightHandSideExpression
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(3, 37, "Line is exceeding max line length. Break line after '&&' in binary expression")]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a binary body expression on same line as function signature, and it exceeds the max line length then wrap the expression at the operator
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_a_function_with_a_binary_body_expression_on_same_line_as_function_signature_and_it_e() {
    let code = r#"// Max line length marker:                                 #
fun foo() = leftHandSideExpression && rightHandSideExpression"#;
    let formattedcode = r#"// Max line length marker:                                 #
fun foo() =
    leftHandSideExpression && rightHandSideExpression"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 13, "Line is exceeding max line length. Break line between assignment and expression"),
        (2, 38, "Line is exceeding max line length. Break line after '&&' in binary expression"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a binary body expression not on same line as function signature, and it exceeds the max line length then wrap the expression at the operator
#[test]
fn given_a_function_with_a_binary_body_expression_not_on_same_line_as_function_signature_and() {
    let code = r#"// Max line length marker:                         #
fun foo() =
    leftHandSideExpression && rightHandSideExpression"#;
    let formattedcode = r#"// Max line length marker:                         #
fun foo() =
    leftHandSideExpression &&
        rightHandSideExpression"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(3, 30, "Line is exceeding max line length. Break line after '&&' in binary expression")]);
    t.assert_formatted(formattedcode);
}

/// Given an if-statement with a binary expression condition, and it exceeds the max line length then wrap the expression at the operator
#[test]
fn given_an_if_statement_with_a_binary_expression_condition_and_it_exceeds_the_max_line_lengt() {
    let code = r#"// Max line length marker:                                #
fun foo() {
    if (leftHandSideExpression && rightHandSideExpression) {
        // do something
    }
}"#;
    let formattedcode = r#"// Max line length marker:                                #
fun foo() {
    if (leftHandSideExpression &&
        rightHandSideExpression) {
        // do something
    }
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(3, 34, "Line is exceeding max line length. Break line after '&&' in binary expression")]);
    t.assert_formatted(formattedcode);
}

/// Given an if-statement with a nested binary expression condition, and it exceeds the max line length then wrap the expression at the operator
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_an_if_statement_with_a_nested_binary_expression_condition_and_it_exceeds_the_max_lin() {
    let code = r#"// Max line length marker:                                   #
fun foo() {
    if ((leftHandSideExpression && rightHandSideExpression) || (leftHandSideLongExpression && rightHandSideLongExpression)) {
        // do something
    }
}"#;
    let formattedcode = r#"// Max line length marker:                                   #
fun foo() {
    if ((leftHandSideExpression && rightHandSideExpression) ||
        (leftHandSideLongExpression &&
            rightHandSideLongExpression)) {
        // do something
    }
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 63, "Line is exceeding max line length. Break line after '||' in binary expression"),
        (3, 94, "Line is exceeding max line length. Break line after '&&' in binary expression"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a binary expression for which the left hand side including the operation reference is exceeding the max line length
#[test]
fn given_a_binary_expression_for_which_the_left_hand_side_including_the_operation_reference_i() {
    let code = r#"// Max line length marker:        #
fun foo(): String {
    return "some longgggggggg txt" +
        "more text"
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a binary expression containing an elvis operator
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_a_binary_expression_containing_an_elvis_operator() {
    let code = r#"// Max line length marker:        #
val foo1 = foo() ?: "foooooooooooooooooo" +
        "bar"
// Do not remove blank line below, it is relevant as both the newline of the blank line and the indent before property foo2 have to be accounted for

val foo2 = foo() ?: "foooooooooooooooooo" +
        "bar""#;
    let formattedcode = r#"// Max line length marker:        #
val foo1 =
    foo()
        ?: "foooooooooooooooooo" +
        "bar"
// Do not remove blank line below, it is relevant as both the newline of the blank line and the indent before property foo2 have to be accounted for

val foo2 =
    foo()
        ?: "foooooooooooooooooo" +
        "bar""#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 12, "Line is exceeding max line length. Break line between assignment and expression"),
        (2, 18, "Line is exceeding max line length. Break line before '?:'"),
        (6, 12, "Line is exceeding max line length. Break line between assignment and expression"),
        (6, 18, "Line is exceeding max line length. Break line before '?:'"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a binary expression inside a raw string literal then do not wrap it
#[test]
fn given_a_binary_expression_inside_a_raw_string_literal_then_do_not_wrap_it() {
    let code = r#"// Max line length marker:           #
val foo =
    """
    foooooooooooooo ${bar * bar - 123}
    """"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a value argument containing a binary expression which causes the line to exceeds the maximum line length
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_a_value_argument_containing_a_binary_expression_which_causes_the_line_to_exceeds_the() {
    let code = r#"// Max line length marker:    #
val foobar1 = Foo(1 * 2 * 3 * 4)
val foobar2 = Foo(bar(1 * 2 * 3))
val foobar3 = Foo(bar("bar" + "bazzzzzzzzzzz"))
val foobar4 = Foo(bar("bar" + "bazzzzzzzzzzzz"))"#;
    let formattedcode = r#"// Max line length marker:    #
val foobar1 = Foo(
    1 * 2 * 3 * 4
)
val foobar2 = Foo(
    bar(1 * 2 * 3)
)
val foobar3 = Foo(
    bar(
        "bar" + "bazzzzzzzzzzz"
    )
)
val foobar4 = Foo(
    bar(
        "bar" +
            "bazzzzzzzzzzzz"
    )
)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addRequiredRuleProviderDependenciesFrom(...)
    // ignored (additional rule): .hasLintViolationsForAdditionalRules(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (4, 23, "Line is exceeding max line length. Break line before expression"),
        (4, 30, "Line is exceeding max line length. Break line after '+' in binary expression"),
        (5, 23, "Line is exceeding max line length. Break line before expression"),
        (5, 30, "Line is exceeding max line length. Break line after '+' in binary expression"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a call expression containing an binary expression value argument, followed by a lambda on the same line, then wrap the lambda
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_a_call_expression_containing_an_binary_expression_value_argument_followed_by_a_lambd() {
    let code = r#"// Max line length marker:       #
fun foo() {
    require(bar != "barrrrrrrr") { "some longgggggggggggggggggg message" }
}"#;
    let formattedcode = r#"// Max line length marker:       #
fun foo() {
    require(bar != "barrrrrrrr") {
        "some longgggggggggggggggggg message"
    }
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addRequiredRuleProviderDependenciesFrom(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_formatted(formattedcode);
}

/// Given an elvis expression exceeding the line length
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes of several passes/rules)"]
fn given_an_elvis_expression_exceeding_the_line_length() {
    let code = r#"// Max line length marker:                            #
val foo = foobar ?: throw UnsupportedOperationException("foobar")"#;
    let formattedcode = r#"// Max line length marker:                            #
val foo =
    foobar
        ?: throw UnsupportedOperationException(
            "foobar"
        )"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Line is exceeding max line length. Break line between assignment and expression"),
        (2, 18, "Line is exceeding max line length. Break line before '?:'"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2128 - Given an elvis expression exceeding the line length
#[test]
fn issue_2128_given_an_elvis_expression_exceeding_the_line_length() {
    let code = r#"// Max line length marker:                            #
val foo =
    bar
        ?: throw UnsupportedOperationException("foobar")"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationForAdditionalRule(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Issue 2492 - Given a binary expression as value argument on a separate line
#[test]
fn issue_2492_given_a_binary_expression_as_value_argument_on_a_separate_line() {
    let code = r#"// Max line length marker:  #
val foo =
    foo(
        "longgggggggggggggg" +
            "foo",
    )"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Issue 2450 - Given a binary expression followed by an EOL comment that causes the max line length to be exceeded, then only report a violation via max-line-length rule
#[test]
fn issue_2450_given_a_binary_expression_followed_by_an_eol_comment_that_causes_the_max_line_l() {
    let code = r#"// Max line length marker:                                  #
val bar = leftHandSideExpression && rightHandSideExpression // Some comment
val foo =
    foobar(
        "foooooooooooooooooooooooooooooooooooooooooooooo" + // Some comment
        "bar"
    )"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Issue 2450 - Given a binary expression including an EOL-comment that causes the max line length to be exceeded then ignore the EOL-comment
#[test]
fn issue_2450_given_a_binary_expression_including_an_eol_comment_that_causes_the_max_line_len() {
    let code = r#"// Max line length marker:                               #
val foo1 = foo() ?: "foooooooooooooooooo" + // some comment
        "bar""#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

}
