//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionLiteralRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper FunctionLiteral.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, max_line_length, remove, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionLiteral",
            rule_set: RULE_SET,
            description: "Parameters and -> of a function literal should be on the same line as the opening brace.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(FunctionLiteral { meta: meta.clone(), indent_config: IndentConfig::from_config(config), max_line_length: max_line_length(config) }),
    }
}

struct FunctionLiteral {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for FunctionLiteral {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FUNCTION_LITERAL) {
            if let Some(list) = tree.find_child(node, VALUE_PARAMETER_LIST) {
                self.visit_value_parameter_list(ctx, list);
            }
            if let Some(arrow) = tree.find_child(node, ARROW) {
                visit_arrow(ctx, node, arrow);
            }
            if let Some(block) = tree.find_child(node, BLOCK) {
                self.visit_block(ctx, node, block);
            }
        }
    }
}

impl FunctionLiteral {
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

    fn visit_value_parameter_list(&self, ctx: &mut FileContext<'_>, list: NodeId) {
        let tree = ctx.tree;
        let count = tree.children(list).filter(|c| tree.kind(*c) == VALUE_PARAMETER).count();
        if count > 1 || self.wrap_first_parameter_to_newline(tree, list) {
            if tree.text_contains(list, '\n') || self.does_not_fit_on_same_line_as_start_of_function_literal(tree, list) {
                self.rewrite_to_multiline_parameter_list(ctx, list);
            } else {
                rewrite_to_single_line_function_literal(ctx, list);
            }
        } else if !tree.text_contains(list, '\n') {
            rewrite_to_single_line_function_literal(ctx, list);
        }
    }

    fn does_not_fit_on_same_line_as_start_of_function_literal(&self, tree: &SyntaxTree, list: NodeId) -> bool {
        let Some(lbrace) = tree.parent(list).and_then(|p| tree.find_child(p, LBRACE)) else { return false };
        let line_length = self.line_length_until(tree, lbrace, Some(lbrace)) + 1 + length_of_parameter_list_when_on_single_line(tree, list) + 3;
        line_length > self.max_line_length
    }

    fn wrap_first_parameter_to_newline(&self, tree: &SyntaxTree, list: NodeId) -> bool {
        // `isFunctionLiteralLambdaWithNonEmptyValueParameterList()`
        let is_lambda_argument = tree.find_child(list, VALUE_PARAMETER).is_some()
            && tree
                .parent(list)
                .filter(|f| tree.kind(*f) == FUNCTION_LITERAL)
                .and_then(|f| tree.parent(f))
                .filter(|l| tree.kind(*l) == LAMBDA_EXPRESSION)
                .and_then(|l| tree.parent(l))
                .is_some_and(|a| tree.kind(a) == LAMBDA_ARGUMENT);
        if !is_lambda_argument {
            return false;
        }
        let Some(first) = tree.find_child(list, VALUE_PARAMETER) else { return false };
        let stop = tree.kt_next_leaf_matching(tree.last_leaf(first), |l| !tree.is_white_space_without_newline(l) && !tree.is_part_of_comment(l));
        let leaves = tree.leaves_on_line(list);
        let leaves = tree.drop_trailing_eol_comment(&leaves);
        let n = leaves.iter().position(|l| stop.is_some() && tree.kt_prev_leaf(*l) == stop).unwrap_or(leaves.len());
        tree.line_length(&leaves[..n]) > self.max_line_length
    }

    fn rewrite_to_multiline_parameter_list(&self, ctx: &mut FileContext<'_>, list: NodeId) {
        let tree = ctx.tree;
        let Some(function_literal) = tree.parent(list) else { return };
        let params: Vec<NodeId> = tree.children(list).filter(|c| tree.kind(*c) == VALUE_PARAMETER).collect();
        for p in params {
            if tree.kt_prev_leaf(p).is_some_and(|l| tree.is_white_space_without_newline(l)) {
                emit_with_fix(ctx, function_literal, tree.start(p), "Newline expected before parameter", || {
                    vec![upsert_whitespace_before(tree, p, self.indent_config.child_indent_of(tree, function_literal))]
                });
            }
        }
        if let Some(arrow) = tree.find_child(function_literal, ARROW) {
            if tree.kt_prev_leaf(arrow).is_some_and(|l| tree.is_white_space_without_newline(l)) {
                emit_with_fix(ctx, function_literal, tree.start(arrow), "Newline expected before arrow", || {
                    vec![upsert_whitespace_before(tree, arrow, self.indent_config.child_indent_of(tree, function_literal))]
                });
            }
            self.wrap_after_arrow(ctx, function_literal, arrow);
        }
        if let Some(rbrace) = tree.find_child(function_literal, RBRACE) {
            self.wrap_before_rbrace(ctx, function_literal, rbrace);
        }
    }

    fn wrap_after_arrow(&self, ctx: &mut FileContext<'_>, visited: NodeId, arrow: NodeId) {
        let tree = ctx.tree;
        if tree.kt_next_leaf(arrow).is_some_and(|l| tree.is_white_space_without_newline(l)) {
            emit_with_fix(ctx, visited, tree.end(arrow) - 1, "Newline expected after arrow", || {
                vec![upsert_whitespace_after(tree, arrow, self.indent_config.sibling_indent_of(tree, arrow))]
            });
        }
    }

    fn wrap_before_rbrace(&self, ctx: &mut FileContext<'_>, visited: NodeId, rbrace: NodeId) {
        let tree = ctx.tree;
        if tree.kt_prev_leaf(rbrace).is_some_and(|l| tree.is_white_space_without_newline(l)) {
            emit_with_fix(ctx, visited, tree.start(rbrace), "Newline expected before closing brace", || {
                vec![upsert_whitespace_before(tree, rbrace, self.indent_config.parent_indent_of(tree, rbrace))]
            });
        }
    }

    fn visit_block(&self, ctx: &mut FileContext<'_>, visited: NodeId, block: NodeId) {
        let tree = ctx.tree;
        let exceeds = || self.max_line_length < self.line_length_until(tree, block, None);
        if !(tree.text_contains(block, '\n') || exceeds()) {
            return;
        }
        if let Some(prev) = tree.prev_code_sibling(block) {
            match tree.kind(prev) {
                ARROW => self.wrap_after_arrow(ctx, visited, prev),
                LBRACE => {
                    let ws = tree.kt_next_leaf(prev).filter(|l| tree.is_white_space(*l));
                    if ws.is_none_or(|w| tree.is_white_space_without_newline(w)) {
                        emit_with_fix(ctx, visited, tree.start(prev), "Newline expected after opening brace", || {
                            vec![upsert_whitespace_after(tree, prev, self.indent_config.child_indent_of(tree, prev))]
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some(rbrace) = tree.next_code_sibling(block).filter(|n| tree.kind(*n) == RBRACE) {
            self.wrap_before_rbrace(ctx, visited, rbrace);
        }
    }
}

fn length_of_parameter_list_when_on_single_line(tree: &SyntaxTree, list: NodeId) -> usize {
    tree.leaves_in_closed_range(list, list)
        .map(|l| if tree.is_white_space(l) { 1 } else { utf16_len(tree.node_text(l)) })
        .sum()
}

fn rewrite_to_single_line_function_literal(ctx: &mut FileContext<'_>, list: NodeId) {
    let tree = ctx.tree;
    let Some(function_literal) = tree.parent(list) else { return };
    // `isPrecededByComment()`: any previous sibling is a comment.
    let preceded_by_comment = tree.prev_sibling_matching(list, |s| tree.is_part_of_comment(s)).is_some();
    if !preceded_by_comment {
        if let Some(ws) = tree.prev_sibling_matching(list, |s| tree.is_white_space_with_newline(s)) {
            emit_with_fix(ctx, function_literal, tree.start(list), "No newline expected before parameter", || {
                vec![upsert_whitespace_before(tree, ws, " ")]
            });
        }
    }
    if let Some(ws) = tree.next_sibling_matching(list, |s| tree.is_white_space(s)).filter(|w| tree.is_white_space_with_newline(*w)) {
        emit_with_fix(ctx, function_literal, tree.end(list), "No newline expected after parameter", || {
            vec![upsert_whitespace_after(tree, ws, " ")]
        });
    }
}

fn visit_arrow(ctx: &mut FileContext<'_>, function_literal: NodeId, arrow: NodeId) {
    let tree = ctx.tree;
    let Some(list) = tree.prev_sibling_matching(arrow, |s| tree.kind(s) == VALUE_PARAMETER_LIST) else { return };
    if tree.find_child(list, VALUE_PARAMETER).is_some() {
        return;
    }
    // `isLambdaExpressionNotWrappedInBlock()`
    if tree
        .ancestor_of_kind(arrow, LAMBDA_EXPRESSION)
        .and_then(|l| tree.parent(l))
        .is_some_and(|p| matches!(tree.kind(p), WHEN_ENTRY | THEN | ELSE))
    {
        return;
    }
    // `isFollowedByNonEmptyBlock()`
    if !tree.next_sibling_matching(arrow, |s| tree.kind(s) == BLOCK).is_some_and(|b| !tree.is_leaf(b)) {
        return;
    }
    emit_with_fix(ctx, function_literal, tree.start(arrow), "Arrow is redundant when parameter list is empty", || {
        let mut edits = vec![remove(tree, arrow)];
        if let Some(ws) = tree.next_sibling(arrow).filter(|n| tree.is_white_space(*n)) {
            edits.push(remove(tree, ws));
        }
        edits
    });
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionLiteralRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::LintTest;

/// The ktlint test class adds `MaxLineLengthRule`.
fn lint(id: &'static str, code: &str) -> LintTest {
    crate::rules::ktlint::test_support::lint(id, code).with_max_line_length_rule()
}

const ID: &str = "FunctionLiteral";

/// Given a single line lambda without parameters
#[test]
fn given_a_single_line_lambda_without_parameters() {
    let code = r#"val foobar = { foo + bar }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline lambda without parameters
#[test]
fn given_a_multiline_lambda_without_parameters() {
    let code = r#"val foobar =
    {
        foo + bar
    }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a lambda with a single parameter fitting on the first line
#[test]
fn given_a_lambda_with_a_single_parameter_fitting_on_the_first_line() {
    let code = r#"val foobar =
    { foo: Foo ->
        foo.repeat(2)
    }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a lambda with a single parameter not on same line as opening brace
#[test]
fn given_a_lambda_with_a_single_parameter_not_on_same_line_as_opening_brace() {
    let code = r#"val foobar =
    {
        foo: Foo ->
        foo.repeat(2)
    }"#;
    let formattedcode = r#"val foobar =
    { foo: Foo ->
        foo.repeat(2)
    }"#;
    let t = lint(ID, code);
    t.assert_violations(&[(3, 9, "No newline expected before parameter")]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda with a single parameter and arrow on separate line
#[test]
fn given_a_lambda_with_a_single_parameter_and_arrow_on_separate_line() {
    let code = r#"val foobar =
    { foo: Foo
        ->
        foo.repeat(2)
    }"#;
    let formattedcode = r#"val foobar =
    { foo: Foo ->
        foo.repeat(2)
    }"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 15, "No newline expected after parameter")]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda with a single parameter not fitting on the first line
#[test]
fn given_a_lambda_with_a_single_parameter_not_fitting_on_the_first_line() {
    let code = r#"// Max line length marker:  #
val foobar =
    { fooooooooooooooo: Foo ->
        foo.repeat(2)
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a call expression followed by a lambda with a single parameter not fitting on the same line as the opening brace
#[test]
fn given_a_call_expression_followed_by_a_lambda_with_a_single_parameter_not_fitting_on_the_sa() {
    let code = r#"// Max line length marker:  #
val foobar =
    barrrrrrrrrr { foooooooooooo: Foo ->
        foo.repeat(2)
    }"#;
    let formattedcode = r#"// Max line length marker:  #
val foobar =
    barrrrrrrrrr {
        foooooooooooo: Foo
        ->
        foo.repeat(2)
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 20, "Newline expected before parameter"),
        (3, 39, "Newline expected before arrow"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda with multiple parameters fitting on the first line
#[test]
fn given_a_lambda_with_multiple_parameters_fitting_on_the_first_line() {
    let code = r#"val foobar =
    { foo: Foo, bar: Bar ->
        foo + bar
    }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a lambda with multiple parameters but not fitting on the first line > Given that max-line-length rule is enabled
#[test]
fn given_a_lambda_with_multiple_parameters_but_not_fitting_on_the_first_line_given_that_max_l() {
    let code = r#"// Max line length marker:  #
val foobar =
    { fooooo: Foo, bar: Bar ->
        foo + bar
    }"#;
    let formattedcode = r#"// Max line length marker:  #
val foobar =
    {
        fooooo: Foo,
        bar: Bar
        ->
        foo + bar
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 7, "Newline expected before parameter"),
        (3, 20, "Newline expected before parameter"),
        (3, 29, "Newline expected before arrow"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda with multiple parameters but not fitting on the first line > Given that max-line-length rule is disabled
#[test]
fn given_a_lambda_with_multiple_parameters_but_not_fitting_on_the_first_line_given_that_max_l_2() {
    let code = r#"// Max line length marker:  #
val foobar =
    { fooooo: Foo, bar: Bar ->
        foo + bar
    }"#;
    // The wrapper always enables max-line-length; a disabled max line length is `maxLineLength: 0`.
    lint(ID, code).prop("maxLineLength", 0).assert_no_violations();
}

/// Given a lambda with multiple parameters of which some are not fitting on line
#[test]
fn given_a_lambda_with_multiple_parameters_of_which_some_are_not_fitting_on_line() {
    let code = r#"// Max line length marker:  #
val foobar =
    { fooooooooooo: Foo, bar: Bar ->
        foo.repeat(2)
    }"#;
    let formattedcode = r#"// Max line length marker:  #
val foobar =
    {
        fooooooooooo: Foo,
        bar: Bar
        ->
        foo.repeat(2)
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 7, "Newline expected before parameter"),
        (3, 26, "Newline expected before parameter"),
        (3, 35, "Newline expected before arrow"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda with a multiline parameter list starting on same line as opening brace
#[test]
fn given_a_lambda_with_a_multiline_parameter_list_starting_on_same_line_as_opening_brace() {
    let code = r#"// Max line length marker:  #
val foobar =
    { foo: Foo,
        bar: Bar ->
        foo + bar
    }"#;
    let formattedcode = r#"// Max line length marker:  #
val foobar =
    {
        foo: Foo,
        bar: Bar
        ->
        foo + bar
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 7, "Newline expected before parameter"),
        (4, 18, "Newline expected before arrow"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda with a multiline parameter list starting on the next line below the opening brace
#[test]
fn given_a_lambda_with_a_multiline_parameter_list_starting_on_the_next_line_below_the_opening() {
    let code = r#"// Max line length marker:  #
val foobar =
    {
        foo: Foo,
        bar: Bar ->
        foo + bar
    }"#;
    let formattedcode = r#"// Max line length marker:  #
val foobar =
    {
        foo: Foo,
        bar: Bar
        ->
        foo + bar
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(5, 18, "Newline expected before arrow")]);
    t.assert_formatted(formattedcode);
}

/// Given a single line parameter list starting on the next line below the opening brace
#[test]
fn given_a_single_line_parameter_list_starting_on_the_next_line_below_the_opening_brace() {
    let code = r#"// Max line length marker:  #
val foobar =
    {
      foo: Foo, bar: Bar ->
        foo + bar
    }"#;
    let formattedcode = r#"// Max line length marker:  #
val foobar =
    { foo: Foo, bar: Bar ->
        foo + bar
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(4, 7, "No newline expected before parameter")]);
    t.assert_formatted(formattedcode);
}

/// Given a single line parameter list starting on the next line below the opening brace and arrow on separate line which can be merged to a single line after opening brace
#[test]
fn given_a_single_line_parameter_list_starting_on_the_next_line_below_the_opening_brace_and_a() {
    let code = r#"// Max line length marker:          #
val foobar =
    {
      foo: Foo, bar: Bar, baz: Baz
      ->
        foo + bar
    }"#;
    let formattedcode = r#"// Max line length marker:          #
val foobar =
    { foo: Foo, bar: Bar, baz: Baz ->
        foo + bar
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (4, 7, "No newline expected before parameter"),
        (4, 35, "No newline expected after parameter"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line parameter list starting on the next line below the opening brace and arrow on separate line which can not be merged to a single line after opening brace
#[test]
fn given_a_single_line_parameter_list_starting_on_the_next_line_below_the_opening_brace_and_a_2() {
    let code = r#"// Max line length marker:         #
val foobar =
    {
        foo: Foo, bar: Bar, baz: Baz
        ->
        foo + bar
    }"#;
    let formattedcode = r#"// Max line length marker:         #
val foobar =
    {
        foo: Foo,
        bar: Bar,
        baz: Baz
        ->
        foo + bar
    }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (4, 19, "Newline expected before parameter"),
        (4, 29, "Newline expected before parameter"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2450 - Given a parameter list followed by EOL comment which causes the max line length to be exceed then only report the violation via the max-line-length rule
#[test]
fn issue_2450_given_a_parameter_list_followed_by_eol_comment_which_causes_the_max_line_length() {
    let code = r#"// Max line length marker:  #
val foobar =
    { foo: Foo // Some comment
        ->
        foo // Some other comment
    }"#;
    // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a single line function literal not exceeding the max line length and having a parameter list
#[test]
fn given_a_single_line_function_literal_not_exceeding_the_max_line_length_and_having_a_parame() {
    let code = r#"// Max line length marker:                     #
val foobar = { foo: Foo, bar: Bar -> foo + bar }"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a single line function literal exceeding the max line length and having a parameter list
#[test]
fn given_a_single_line_function_literal_exceeding_the_max_line_length_and_having_a_parameter() {
    let code = r#"// Max line length marker:                    #
val foobar = { foo: Foo, bar: Bar -> foo + bar }"#;
    let formattedcode = r#"// Max line length marker:                    #
val foobar = { foo: Foo, bar: Bar ->
    foo + bar
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 36, "Newline expected after arrow"),
        (2, 48, "Newline expected before closing brace"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a multiline code block starting on same line a arrow
#[test]
fn given_a_multiline_code_block_starting_on_same_line_a_arrow() {
    let code = r#"// Max line length marker:               #
val foobar = { foo: Foo, bar: Bar -> foo +
    bar
}"#;
    let formattedcode = r#"// Max line length marker:               #
val foobar = { foo: Foo, bar: Bar ->
    foo +
    bar
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(2, 36, "Newline expected after arrow")]);
    t.assert_formatted(formattedcode);
}

/// Given a single line function literal without parameters that exceeds the maximum line length
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn given_a_single_line_function_literal_without_parameters_that_exceeds_the_maximum_line_leng() {
    let code = r#"// Max line length marker:    #
val foobar = { it.foo().bar().foobar() }
val foo = bar.filter { it > 2 }!!.takeIf { it.count() > 100 }.map { it * it }
    ?.sum()!!"#;
    let formattedcode = r#"// Max line length marker:    #
val foobar = {
    it
        .foo()
        .bar()
        .foobar()
}
val foo =
    bar
        .filter { it > 2 }!!
        .takeIf {
            it.count() > 100
        }.map { it * it }
        ?.sum()!!"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addRequiredRuleProviderDependenciesFrom(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 14, "Newline expected after opening brace"),
        (2, 40, "Newline expected before closing brace"),
        (3, 22, "Newline expected after opening brace"),
        (3, 31, "Newline expected before closing brace"),
        (3, 42, "Newline expected after opening brace"),
        (3, 61, "Newline expected before closing brace"),
        (3, 67, "Newline expected after opening brace"),
        (3, 77, "Newline expected before closing brace"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2331 - Given a function literal with redundant arrow
#[test]
fn issue_2331_given_a_function_literal_with_redundant_arrow() {
    let code = r#"fun foo(block: () -> Unit): Unit = foo { -> block() }"#;
    let formattedcode = r#"fun foo(block: () -> Unit): Unit = foo { block() }"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 42, "Arrow is redundant when parameter list is empty")]);
    t.assert_formatted(formattedcode);
}

/// Issue 2465 - Given a function literal without parameters and with an empty block then do not remove the arrow
#[test]
fn issue_2465_given_a_function_literal_without_parameters_and_with_an_empty_block_then_do_not() {
    let code = r#"fun foo(block: () -> Unit): Unit = foo { -> }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2450 - Given function literal with an EOL-comment as body then do not throw an exception
#[test]
fn issue_2450_given_function_literal_with_an_eol_comment_as_body_then_do_not_throw_an_excepti() {
    let code = r#"fun foo() {
    shouldFail<IllegalArgumentException>(sinceKotlin = "255.255.255") {
        // no-op
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2758 - Given function literal with an arrow without parameters arrow literal as leaf of when then do not remove the arrow
#[test]
fn issue_2758_given_function_literal_with_an_arrow_without_parameters_arrow_literal_as_leaf_o() {
    let code = r#"val foo =
    when {
        false -> { -> "bar" }
        else -> { -> "baz" }
    }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2758 - Given function literal with an arrow without parameters arrow literal not as leaf of when then do remove the arrow
#[test]
fn issue_2758_given_function_literal_with_an_arrow_without_parameters_arrow_literal_not_as_le() {
    let code = r#"val foo =
    when {
        false -> { { -> "bar" } }
        else -> { { -> "baz" } }
    }"#;
    let formattedcode = r#"val foo =
    when {
        false -> { { "bar" } }
        else -> { { "baz" } }
    }"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 22, "Arrow is redundant when parameter list is empty"),
        (4, 21, "Arrow is redundant when parameter list is empty"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2758 - Given function literal with an arrow without parameters arrow literal as leaf of if then do not remove the arrow
#[test]
fn issue_2758_given_function_literal_with_an_arrow_without_parameters_arrow_literal_as_leaf_o_2() {
    let code = r#"val foo = if (cond) { -> "bar" } else { -> "baz" }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2758 - Given function literal with an arrow without parameters arrow literal not as leaf of if then do remove the arrow
#[test]
fn issue_2758_given_function_literal_with_an_arrow_without_parameters_arrow_literal_not_as_le_2() {
    let code = r#"val foo = if (cond) {
    { -> "bar" }
} else {
    { -> "baz" }
}"#;
    let formattedcode = r#"val foo = if (cond) {
    { "bar" }
} else {
    { "baz" }
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 7, "Arrow is redundant when parameter list is empty"),
        (4, 7, "Arrow is redundant when parameter list is empty"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2850 - Given function literal with a comment before the parameter list which contains a redundant parameter then do remove the redundant parameter but keep the comment
#[test]
fn issue_2850_given_function_literal_with_a_comment_before_the_parameter_list_which_contains() {
    let code = r#"val foo1 =
    {
        // some comment
        foo: String -> "foo = " + foo
    }
val foo2 =
    { // some comment
        foo: String -> "foo = " + foo
    }
val foo3 =
    {
        /* some comment */
        foo: String -> "foo = " + foo
    }
val foo4 =
    { /* some comment */
        foo: String -> "foo = " + foo
    }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
