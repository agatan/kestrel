//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ChainMethodContinuationRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ChainMethodContinuation.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, emit_with_fix, max_line_length, remove, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ChainMethodContinuation",
            rule_set: RULE_SET,
            description: "Checks if condition chaining is wrapped right",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            // ktlint's `unset` (no forced wrapping) is accepted as well.
            let force = match config.str_or("forceMultilineWhenChainOperatorCountGreaterOrEqualThan", "4").as_str() {
                "unset" => 0,
                v => v.trim().parse::<i64>().unwrap_or(4),
            };
            Box::new(ChainMethodContinuation {
                meta: meta.clone(),
                indent_config: IndentConfig::from_config(config),
                max_line_length: max_line_length(config),
                force_multiline_count: if force > 0 { force as usize } else { usize::MAX },
            })
        },
    }
}

struct ChainMethodContinuation {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
    /// `FORCE_MULTILINE_WHEN_CHAIN_OPERATOR_COUNT_GREATER_OR_EQUAL_THAN_PROPERTY`.
    force_multiline_count: usize,
}

/// `ChainedExpression`.
#[derive(Clone)]
struct ChainedExpression {
    root: NodeId,
    chain_operators: Vec<NodeId>,
    newline_before_first: bool,
    newline_between_first_and_last: bool,
    newline_after_last: bool,
}

impl ChainedExpression {
    fn contains_newline(c: &Option<ChainedExpression>) -> bool {
        c.as_ref().is_some_and(|c| c.newline_before_first || c.newline_between_first_and_last || c.newline_after_last)
    }
}

fn is_chain_operator(tree: &SyntaxTree, n: NodeId) -> bool {
    matches!(tree.kind(n), DOT | SAFE_ACCESS)
}

fn is_preceded_by_newline_sibling(tree: &SyntaxTree, n: NodeId) -> bool {
    tree.prev_sibling_matching(n, |s| tree.is_white_space_with_newline(s)).is_some()
}

/// `ChainedExpression.createFrom(chainOperator)`.
fn create_from(tree: &SyntaxTree, op: NodeId) -> Option<ChainedExpression> {
    let mut chain_parent = tree.parent(op)?;
    while let Some(p) = tree
        .parent(chain_parent)
        .filter(|p| matches!(tree.kind(*p), ARRAY_ACCESS_EXPRESSION | CALL_EXPRESSION | DOT_QUALIFIED_EXPRESSION | POSTFIX_EXPRESSION | PREFIX_EXPRESSION | SAFE_ACCESS_EXPRESSION))
    {
        chain_parent = p;
    }
    // ktlint throws (requireNotNull) when no chained expression can be built; skip instead.
    to_chained_expression(tree, chain_parent)
}

fn to_chained_expression(tree: &SyntaxTree, node: NodeId) -> Option<ChainedExpression> {
    match tree.kind(node) {
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => {
            let op = tree.children(node).find(|c| is_chain_operator(tree, *c))?;
            let base = create_base_chained_expression(tree, node, op);
            Some(match base.chain_operators.len() {
                1 => ChainedExpression {
                    newline_before_first: tree.prev_code_sibling(op).is_some_and(|p| tree.text_contains(p, '\n'))
                        || is_preceded_by_newline_sibling(tree, op),
                    newline_between_first_and_last: false,
                    ..base
                },
                2 if !base.newline_between_first_and_last => {
                    let first = base.chain_operators[0];
                    ChainedExpression { newline_between_first_and_last: is_preceded_by_newline_sibling(tree, first), ..base }
                }
                _ => base,
            })
        }
        CALL_EXPRESSION | ARRAY_ACCESS_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION => {
            let mut found = tree.children(node).filter_map(|c| to_chained_expression(tree, c));
            let first = found.next()?;
            if found.next().is_some() {
                return None;
            }
            Some(first)
        }
        _ => None,
    }
}

fn create_base_chained_expression(tree: &SyntaxTree, root: NodeId, op: NodeId) -> ChainedExpression {
    let before = tree.prev_code_sibling(op).and_then(|p| to_chained_expression(tree, p));
    let next = tree.next_code_sibling(op);
    let after = next.and_then(|n| to_chained_expression(tree, n));
    let newline_after = ChainedExpression::contains_newline(&after)
        || next.is_some_and(|n| tree.text_contains(n, '\n'))
        || tree.next_sibling_matching(op, |s| tree.is_white_space_with_newline(s)).is_some();
    let mut ops = before.as_ref().map(|b| b.chain_operators.clone()).unwrap_or_default();
    ops.push(op);
    if let Some(a) = &after {
        ops.extend(a.chain_operators.iter().copied());
    }
    let newline_between = before.as_ref().is_some_and(|b| b.newline_between_first_and_last || b.newline_after_last)
        || is_preceded_by_newline_sibling(tree, op);
    ChainedExpression {
        root,
        chain_operators: ops,
        newline_before_first: before.as_ref().is_some_and(|b| b.newline_before_first),
        newline_between_first_and_last: newline_between,
        newline_after_last: newline_after,
    }
}

impl Rule for ChainMethodContinuation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [DOT, SAFE_ACCESS] {
            for &op in ctx.nodes(kind) {
                if !tree.parent(op).is_some_and(|p| matches!(tree.kind(p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)) {
                    continue;
                }
                let Some(chain) = create_from(tree, op) else { continue };
                if chain.chain_operators.first() != Some(&op) {
                    continue;
                }
                if tree.parent(chain.root).is_some_and(|p| matches!(tree.kind(p), IMPORT_DIRECTIVE | PACKAGE_DIRECTIVE | LONG_STRING_TEMPLATE_ENTRY)) {
                    continue;
                }
                self.fix_whitespace_before_chain_operators(ctx, &chain);
                // `disallowCommentBetweenDotAndCallExpression`
                for &o in &chain.chain_operators {
                    if let Some(c) = tree.next_sibling_matching(o, |s| !tree.is_white_space(s)).filter(|c| tree.is_part_of_comment(*c)) {
                        emit(ctx, op, tree.start(c), "No comment expected at this location in method chain");
                    }
                }
                // `fixWhiteSpaceAfterChainOperators`
                for &o in &chain.chain_operators {
                    if let Some(ws) = tree.kt_next_leaf(o).filter(|l| tree.is_white_space_with_newline(*l)) {
                        let text = tree.node_text(o);
                        emit_with_fix(ctx, op, tree.start(ws) - 1, format!("Unexpected newline after '{text}'"), || vec![remove(tree, ws)]);
                    }
                }
            }
        }
    }
}

impl ChainMethodContinuation {
    fn wrap_before_chain_operator(&self, tree: &SyntaxTree, c: &ChainedExpression) -> bool {
        if c.newline_between_first_and_last {
            return true;
        }
        let on_string_template = tree.prev_code_sibling(c.chain_operators[0]).is_some_and(|p| tree.kind(p) == STRING_TEMPLATE);
        if on_string_template && !c.newline_after_last {
            return false;
        }
        if !c.newline_before_first && !c.newline_after_last {
            return c.chain_operators.len() >= self.force_multiline_count;
        }
        false
    }

    fn exceeds_max_line_length(&self, tree: &SyntaxTree, c: &ChainedExpression) -> bool {
        if tree.parent(c.root).is_some_and(|p| tree.kind(p) == BINARY_EXPRESSION) {
            return false;
        }
        let Some(&last) = c.chain_operators.last() else { return false };
        // `startOfLambdaArgumentInCallExpressionOrNull()`
        let lambda_lbrace = tree
            .next_code_sibling(last)
            .filter(|n| tree.kind(*n) == CALL_EXPRESSION)
            .and_then(|n| tree.find_child(n, LAMBDA_ARGUMENT))
            .and_then(|n| tree.find_child(n, LAMBDA_EXPRESSION))
            .and_then(|n| tree.find_child(n, FUNCTION_LITERAL))
            .and_then(|n| tree.find_child(n, LBRACE));
        let stop = lambda_lbrace.or_else(|| tree.kt_next_leaf(tree.last_leaf(c.root)));
        let leaves = tree.leaves_on_line(c.root);
        let leaves = tree.drop_trailing_eol_comment(&leaves);
        let n = leaves.iter().position(|l| Some(*l) == stop).unwrap_or(leaves.len());
        tree.line_length(&leaves[..n]) > self.max_line_length
    }

    fn fix_whitespace_before_chain_operators(&self, ctx: &mut FileContext<'_>, c: &ChainedExpression) {
        let tree = ctx.tree;
        let wrap = self.wrap_before_chain_operator(tree, c);
        let exceeds = self.exceeds_max_line_length(tree, c);
        let visited = c.chain_operators[0];
        for &op in &c.chain_operators {
            let Some(parent) = tree.parent(op) else { continue };
            // `isJavaClassReferenceExpression()`
            if tree.kind(parent) == DOT_QUALIFIED_EXPRESSION
                && tree.prev_code_sibling(op).is_some_and(|p| tree.kind(p) == CLASS_LITERAL_EXPRESSION)
                && tree.next_code_sibling(op).is_some_and(|n| tree.kind(n) == REFERENCE_EXPRESSION && tree.node_text(tree.first_leaf(n)) == "java")
            {
                continue;
            }
            if is_nested_reference_expression(tree, parent) {
                continue;
            }
            if self.should_be_on_same_line_as_closing_element(tree, op) {
                if let Some(ws) = tree.kt_prev_leaf(op).filter(|l| tree.is_white_space_with_newline(*l)) {
                    emit_with_fix(ctx, visited, tree.start(op), format!("Unexpected newline before '{}'", tree.node_text(op)), || vec![remove(tree, ws)]);
                }
            } else if wrap || exceeds || tree.children(parent).any(|c| tree.is_part_of_comment(c)) {
                let prev = tree.kt_prev_leaf(op).filter(|l| !tree.is_code(*l));
                if prev.is_none_or(|p| tree.is_part_of_comment(p) || tree.is_white_space_without_newline(p)) {
                    emit_with_fix(ctx, visited, tree.start(op), format!("Expected newline before '{}'", tree.node_text(op)), || {
                        vec![upsert_whitespace_before(tree, op, self.indent_config.child_indent_of(tree, parent))]
                    });
                }
            }
        }
    }

    /// `shouldBeOnSameLineAsClosingElementOfPreviousExpressionInMethodChain()`.
    fn should_be_on_same_line_as_closing_element(&self, tree: &SyntaxTree, op: NodeId) -> bool {
        let Some(closing) = tree.kt_prev_leaf_matching(op, |l| !tree.is_white_space(l) && tree.text_len(l) != 0) else { return false };
        if !matches!(tree.kind(closing), CLOSING_QUOTE | RBRACE | RBRACKET | RPAR) {
            return false;
        }
        tree.kt_prev_leaf(closing).is_some_and(|l| tree.is_white_space_with_newline(l))
            || (tree.kind(closing) == CLOSING_QUOTE
                && tree
                    .parent(closing)
                    .filter(|p| tree.kind(*p) == STRING_TEMPLATE)
                    .is_some_and(|t| tree.children(t).any(|c| tree.node_text(c) == "\n")))
    }
}

/// `isNestedReferenceExpression()` on the chain operator's parent.
fn is_nested_reference_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    let rhs_ref = |n: NodeId| tree.last_child(n).is_some_and(|l| tree.kind(l) == REFERENCE_EXPRESSION);
    tree.kind(node) == DOT_QUALIFIED_EXPRESSION
        && tree.first_child(node).is_some_and(|f| tree.kind(f) == REFERENCE_EXPRESSION || rhs_ref(f))
        && rhs_ref(node)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)]
mod tests {
//! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ChainMethodContinuationRuleTest.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust (lint expectations only).
use crate::rules::ktlint::test_support::LintTest;

/// The ktlint test class adds `MaxLineLengthRule`.
fn lint(id: &'static str, code: &str) -> LintTest {
    crate::rules::ktlint::test_support::lint(id, code).with_max_line_length_rule()
}

const ID: &str = "ChainMethodContinuation";

/// Given that no maximum line length is set, and a single line method chain does not exceed the maximum number of chain operators then do not wrap
#[test]
fn given_that_no_maximum_line_length_is_set_and_a_single_line_method_chain_does_not_exceed_th() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).filter { it > 2 }!!.takeIf { it.count() > 100 }?.sum()!!"#);
    t.assert_no_violations();
}

/// Given that no maximum line length is set, and a single line method chain does exceed the maximum number of chain operators then wrap
#[test]
fn given_that_no_maximum_line_length_is_set_and_a_single_line_method_chain_does_exceed_the_ma() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).filter { it > 2 }!!.takeIf { it.count() > 100 }?.sum()!!"#).prop("forceMultilineWhenChainOperatorCountGreaterOrEqualThan", "3");
    t.assert_violations(&[(1, 26, "Expected newline before '.'"), (1, 46, "Expected newline before '.'"), (1, 74, "Expected newline before '?.'")]);
}

/// Given that maximum line length is set but not exceeded, and a single line method chain does not exceed the maximum line length then do not wrap
#[test]
fn given_that_maximum_line_length_is_set_but_not_exceeded_and_a_single_line_method_chain_does() {
    let t = lint(ID, r#"// Max line length marker:                                                                       #
val foo = listOf(1, 2, 3).filter { it > 2 }!!.takeIf { it.count() > 100 }.map { it * it }?.sum()!!"#).prop("forceMultilineWhenChainOperatorCountGreaterOrEqualThan", "5").set_max_line_length();
    t.assert_no_violations();
}

/// Given that maximum line length is set, and a single line method chain does exceed the maximum line length then wrap
#[test]
fn given_that_maximum_line_length_is_set_and_a_single_line_method_chain_does_exceed_the_maxim() {
    let t = lint(ID, r#"// Max line length marker:                           #
val foo = "foo".filter { it.isUpperCase() }.lowercase()"#).set_max_line_length();
    t.assert_violations(&[(2, 16, "Expected newline before '.'"), (2, 44, "Expected newline before '.'")]);
}

/// Given method chain which is correctly wrapped as multiline
#[test]
fn given_method_chain_which_is_correctly_wrapped_as_multiline() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3)
    .filter { it > 2 }!!
    .takeIf { it.count() > 100 }
    .map {
        it * it
    }?.sum()!!"#);
    t.assert_no_violations();
}

/// Given a method chain which wrapped after the dot operator instead of before the dot operator
#[test]
fn given_a_method_chain_which_wrapped_after_the_dot_operator_instead_of_before_the_dot_operat() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).
    filter { it > 2 }.
    filter {
        it > 2
    }.
    sum()"#);
    t.assert_violations(&[(1, 26, "Expected newline before '.'"), (1, 26, "Unexpected newline after '.'"), (2, 22, "Expected newline before '.'"), (2, 22, "Unexpected newline after '.'"), (5, 6, "Unexpected newline after '.'")]);
}

/// Given a method chain on the same line as the previous method chain
#[test]
fn given_a_method_chain_on_the_same_line_as_the_previous_method_chain() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3, 4).
    filter { it > 2 }.filter { it > 3 }.
    filter {
        it > 4
    }.
    sum().dec()"#);
    t.assert_violations(&[(1, 29, "Expected newline before '.'"), (1, 29, "Unexpected newline after '.'"), (2, 22, "Expected newline before '.'"), (2, 40, "Expected newline before '.'"), (2, 40, "Unexpected newline after '.'"), (5, 6, "Unexpected newline after '.'"), (6, 10, "Expected newline before '.'")]);
}

/// Given next method chain which is incorrectly wrapped with !! operator
#[test]
fn given_next_method_chain_which_is_incorrectly_wrapped_with_operator() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3)!!.
    filter { it > 2 }!!.
    filter {
        it > 2
    }!!.
    sum()"#);
    t.assert_violations(&[(1, 28, "Expected newline before '.'"), (1, 28, "Unexpected newline after '.'"), (2, 24, "Expected newline before '.'"), (2, 24, "Unexpected newline after '.'"), (5, 8, "Expected newline before '.'"), (5, 8, "Unexpected newline after '.'")]);
}

/// Given next method chain which is incorrectly wrapped with safe dot operator
#[test]
fn given_next_method_chain_which_is_incorrectly_wrapped_with_safe_dot_operator() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3)?.
    filter { it > 2 }?.
    filter {
        it > 2
    }?.
    sum()"#);
    t.assert_violations(&[(1, 26, "Expected newline before '?.'"), (1, 27, "Unexpected newline after '?.'"), (2, 22, "Expected newline before '?.'"), (2, 23, "Unexpected newline after '?.'"), (5, 7, "Unexpected newline after '?.'")]);
}

/// Given that first method in chain has a closing parenthesis on a separate line
#[test]
fn given_that_first_method_in_chain_has_a_closing_parenthesis_on_a_separate_line() {
    let t = lint(ID, r#"val foo = listOf(
    1,
    2,
    3
)
.sum()"#);
    t.assert_violations(&[(6, 1, "Unexpected newline before '.'")]);
}

/// Given that first method in chain has a closing brace on a separate line
#[test]
fn given_that_first_method_in_chain_has_a_closing_brace_on_a_separate_line() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3)
    .filter {
        it > 2
    }
    .sum()"#);
    t.assert_violations(&[(5, 5, "Unexpected newline before '.'")]);
}

/// Given that first method in chain has a closing bracket on a separate line
#[test]
fn given_that_first_method_in_chain_has_a_closing_bracket_on_a_separate_line() {
    let t = lint(ID, r#"val foo =
    matrix[
        row,
        column,
    ]
    .foo()"#);
    t.assert_violations(&[(6, 5, "Unexpected newline before '.'")]);
}

/// Given that first method in chain has a closing quotes on a separate line
#[test]
fn given_that_first_method_in_chain_has_a_closing_quotes_on_a_separate_line() {
    let t = lint(ID, r#"val foo =
    """
    Some text
    """
    .trimIndent()"#);
    t.assert_violations(&[(5, 5, "Unexpected newline before '.'")]);
}

/// Given a multiline method chain which is correctly wrapped
#[test]
fn given_a_multiline_method_chain_which_is_correctly_wrapped() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3)
    .filter { it > 2 }
    .sum()
val foo2 = listOf(1, 2, 3)
    .filter { it > 2 }!!
    .sum()
val foo3 = listOf(1, 2, 3)
.filter { it > 2 }!!
    ?.sum()"#);
    t.assert_no_violations();
}

/// Given a multiline method chain which is not correctly wrapped
#[test]
fn given_a_multiline_method_chain_which_is_not_correctly_wrapped() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3).filter { it > 2 }
    .sum()
val foo2 = listOf(1, 2, 3).filter { it > 2 }!!
    .sum()
val foo3 = listOf(1, 2, 3).filter { it > 2 }!!
    ?.sum()"#);
    t.assert_violations(&[(1, 27, "Expected newline before '.'"), (3, 27, "Expected newline before '.'"), (5, 27, "Expected newline before '.'")]);
}

/// Given next chain which is incorrectly wrapped chain operator in object declaration
#[test]
fn given_next_chain_which_is_incorrectly_wrapped_chain_operator_in_object_declaration() {
    let t = lint(ID, r#"val foo = object : Runnable {
    override fun run() {
        /* no-op */
    }
}.
    run()"#);
    t.assert_violations(&[(5, 2, "Unexpected newline after '.'")]);
}

/// Given nested chains which are correctly wrapped
#[test]
fn given_nested_chains_which_are_correctly_wrapped() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3)
    .filter {
        listOf(1, 2, 3).map { it * it }.size > 1
    }!!
    .map {
        it * it
    }"#);
    t.assert_no_violations();
}

/// Given nested chains which are incorrectly wrapped
#[test]
fn given_nested_chains_which_are_incorrectly_wrapped() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).
    filter {
        listOf(1, 2, 3).
            map {
                it * it
            }.size > 1
    }!!.
    map {
        it * it
    }"#);
    t.assert_violations(&[(1, 26, "Expected newline before '.'"), (1, 26, "Unexpected newline after '.'"), (3, 24, "Expected newline before '.'"), (3, 24, "Unexpected newline after '.'"), (7, 8, "Expected newline before '.'"), (7, 8, "Unexpected newline after '.'")]);
}

/// Given a multiline method chain then wrap each method chain to a separate line
#[test]
fn given_a_multiline_method_chain_then_wrap_each_method_chain_to_a_separate_line() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3)
    .bar().foo()?.fooBar()
val foo2 = listOf(1, 2, 3).bar()
    .foo()?.fooBar()
val foo3 = listOf(1, 2, 3).bar().foo()
    ?.fooBar()"#);
    t.assert_violations(&[(2, 11, "Expected newline before '.'"), (2, 17, "Expected newline before '?.'"), (3, 27, "Expected newline before '.'"), (4, 11, "Expected newline before '?.'"), (5, 27, "Expected newline before '.'"), (5, 33, "Expected newline before '.'")]);
}

/// Given a simple multiline method chain then do not wrap
#[test]
fn given_a_simple_multiline_method_chain_then_do_not_wrap() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).map {
    it.foo()
}"#);
    t.assert_no_violations();
}

/// Given a raw string literal which exceeds the maximum line length and contains a dot qualified expression
#[test]
fn given_a_raw_string_literal_which_exceeds_the_maximum_line_length_and_contains_a_dot_qualif() {
    let t = lint(ID, r#"// Max line length marker:  #
val foo =
    """
    Some text and a $.{foo.bar}
    """"#).set_max_line_length();
    t.assert_no_violations();
}

/// Given a multiline raw string literal followed by multiple chains on the same line as the closing quotes
#[test]
fn given_a_multiline_raw_string_literal_followed_by_multiple_chains_on_the_same_line_as_the_c() {
    let t = lint(ID, r#"val foo =
    """
    Some text
    """.trimIndent().uppercase()"#);
    t.assert_no_violations();
}

/// Given a Java class literal expression which exceeds the maximum line length then do not break on the dot between 'class' and 'java'
#[test]
fn given_a_java_class_literal_expression_which_exceeds_the_maximum_line_length_then_do_not_br() {
    let t = lint(ID, r#"// Max line length marker:                        #
val foo1 = Foo::class.java.canonicalName
val foo2 = Foo::class.java.canonicalName.uppercase()"#).set_max_line_length();
    t.assert_violations(&[(3, 41, "Expected newline before '.'")]);
}

/// Wrapping the argument has precedence above wrapping on the chain operator
#[test]
fn wrapping_the_argument_has_precedence_above_wrapping_on_the_chain_operator() {
    let t = lint(ID, r#"// Max line length marker:                         #
val foo1 = requireNotNull(bar.filter { it == "bar" }) { "some message" }
val foo2 = requireNotNull(bar?.filter { it == "bar" }) { "some message" }"#).set_max_line_length();
    t.assert_no_violations();
}

/// Given the argument-list-wrapping and function-literal rules are enabled
#[test]
fn given_the_argument_list_wrapping_and_function_literal_rules_are_enabled() {
    let t = lint(ID, r#"// Max line length marker:   #
val foo1 = requireNotNull(bar.filter { it == "bar" }) { "some message" }
val foo2 = requireNotNull(bar?.filter { it == "bar" }) { "some message" }"#).set_max_line_length();
    t.assert_violations(&[(2, 30, "Expected newline before '.'"), (3, 30, "Expected newline before '?.'")]);
}

/// Given the argument-list-wrapping, function-literal, multiline-expression and indent rules are enabled
#[test]
fn given_the_argument_list_wrapping_function_literal_multiline_expression_and_indent_rules_ar() {
    let t = lint(ID, r#"// Max line length marker:   #
val foo1 = requireNotNull(bar.filter { it == "bar" }) { "some message" }
val foo2 = requireNotNull(bar?.filter { it == "bar" }) { "some message" }"#).set_max_line_length();
    t.assert_violations(&[(2, 30, "Expected newline before '.'"), (3, 30, "Expected newline before '?.'")]);
}

/// Given a single line chained expression, not exceeding max line length, with too many chain operators
#[test]
fn given_a_single_line_chained_expression_not_exceeding_max_line_length_with_too_many_chain_o() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).foo1().foo2().foo3().foo4().foo5().foo6()"#);
    t.assert_violations(&[(1, 26, "Expected newline before '.'"), (1, 33, "Expected newline before '.'"), (1, 40, "Expected newline before '.'"), (1, 47, "Expected newline before '.'"), (1, 54, "Expected newline before '.'"), (1, 61, "Expected newline before '.'")]);
}

/// Given a chained method including an array access expression
#[test]
fn given_a_chained_method_including_an_array_access_expression() {
    let t = lint(ID, r#"val foo =
    arrayOf(1, 2, 3).bar[0].foo()
        ?.foobar()"#);
    t.assert_violations(&[(2, 21, "Expected newline before '.'"), (2, 28, "Expected newline before '.'")]);
}

/// Comments between a DOT chain operator and the next chained method are disallowed
#[test]
fn comments_between_a_dot_chain_operator_and_the_next_chained_method_are_disallowed() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3)
    ./** some comment */size
val foo2 = listOf(1, 2, 3)
    ./** some comment */single()
val foo3 = listOf(1, 2, 3)
    ./** some comment */filter { it > 2 }
val foo4 = listOf(1, 2, 3)
    ./* some comment */size
val foo5 = listOf(1, 2, 3)
    ./* some comment */single()
val foo6 = listOf(1, 2, 3)
    ./* some comment */filter { it > 2 }
val foo7 = listOf(1, 2, 3)
    .// some comment
    size
val foo8 = listOf(1, 2, 3)
    .// some comment
    single()
val foo9 = listOf(1, 2, 3)
    .// some comment
    filter { it > 2 }"#);
    t.assert_violations(&[(2, 6, "No comment expected at this location in method chain"), (4, 6, "No comment expected at this location in method chain"), (6, 6, "No comment expected at this location in method chain"), (8, 6, "No comment expected at this location in method chain"), (10, 6, "No comment expected at this location in method chain"), (12, 6, "No comment expected at this location in method chain"), (14, 6, "No comment expected at this location in method chain"), (17, 6, "No comment expected at this location in method chain"), (20, 6, "No comment expected at this location in method chain")]);
}

/// Comments between a SAFE ACCESS chain operator and the next chained method are disallowed
#[test]
fn comments_between_a_safe_access_chain_operator_and_the_next_chained_method_are_disallowed() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3)
    ?./** some comment */size
val foo2 = listOf(1, 2, 3)
    ?./** some comment */single()
val foo3 = listOf(1, 2, 3)
    ?./** some comment */filter { it > 2 }
val foo4 = listOf(1, 2, 3)
    ?./* some comment */size
val foo5 = listOf(1, 2, 3)
    ?./* some comment */single()
val foo6 = listOf(1, 2, 3)
    ?./* some comment */filter { it > 2 }
val foo7 = listOf(1, 2, 3)
    ?.// some comment
    size
val foo8 = listOf(1, 2, 3)
    ?.// some comment
    single()
val foo9 = listOf(1, 2, 3)
    ?.// some comment
    filter { it > 2 }"#);
    t.assert_violations(&[(2, 7, "No comment expected at this location in method chain"), (4, 7, "No comment expected at this location in method chain"), (6, 7, "No comment expected at this location in method chain"), (8, 7, "No comment expected at this location in method chain"), (10, 7, "No comment expected at this location in method chain"), (12, 7, "No comment expected at this location in method chain"), (14, 7, "No comment expected at this location in method chain"), (17, 7, "No comment expected at this location in method chain"), (20, 7, "No comment expected at this location in method chain")]);
}

/// Given a single line method chain with comments before the chain operator
#[test]
fn given_a_single_line_method_chain_with_comments_before_the_chain_operator() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3) /* 1 */ .filter { it > 2 }!! /* 2 */ .takeIf { it.count() > 100 } /* 3 */?.sum()!!"#);
    t.assert_violations(&[(1, 35, "Expected newline before '.'"), (1, 64, "Expected newline before '.'"), (1, 100, "Expected newline before '?.'")]);
}

/// Given a multiline method chain with comments at end of previous line and chain operator on the next line
#[test]
fn given_a_multiline_method_chain_with_comments_at_end_of_previous_line_and_chain_operator_on() {
    let t = lint(ID, r#"val foo1 = listOf(1, 2, 3) /* 1 */
    .filter { it > 2 }!! /* 2 */
    .takeIf { it.count() > 100 } /* 3 */
    ?.sum()!!
val foo2 = listOf(1, 2, 3) // 1
    .filter { it > 2 }!! // 2
    .takeIf { it.count() > 100 } // 3
    ?.sum()!!"#);
    t.assert_no_violations();
}

/// Given method chain which is incorrectly wrapped with dot operator with block comments
#[test]
fn given_method_chain_which_is_incorrectly_wrapped_with_dot_operator_with_block_comments() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3)/* 1 */.filter {
        it > 2
    }/* 2 */.sum()"#);
    t.assert_violations(&[(1, 33, "Expected newline before '.'"), (3, 13, "Expected newline before '.'")]);
}

/// Given method chain which is incorrectly wrapped in next line with previous RBrace with block comments
#[test]
fn given_method_chain_which_is_incorrectly_wrapped_in_next_line_with_previous_rbrace_with_blo() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).filter {
    it > 2
} // 1
  /* 2 */.sum()"#);
    t.assert_violations(&[(1, 26, "Expected newline before '.'"), (4, 10, "Expected newline before '.'")]);
}

/// Given method chain which is incorrectly wrapped in next line with previous RBrace with single line comments
#[test]
fn given_method_chain_which_is_incorrectly_wrapped_in_next_line_with_previous_rbrace_with_sin() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).filter {
    it > 2
}// 1
    .sum()"#);
    t.assert_violations(&[(1, 26, "Expected newline before '.'")]);
}

/// Issue 2304 - Given a dot qualified expression in which the call expression returns a function which is called with value argument
#[test]
fn issue_2304_given_a_dot_qualified_expression_in_which_the_call_expression_returns_a_functio() {
    let t = lint(ID, r#"fun foo(baz: Baz) = bar.get()(baz)"#);
    t.assert_no_violations();
}

/// Issue 2304 - Given a dot qualified expression in which the call expression returns a function which is called with value argument and has a trailing lambda
#[test]
fn issue_2304_given_a_dot_qualified_expression_in_which_the_call_expression_returns_a_functio_2() {
    let t = lint(ID, r#"fun foo(baz: Baz) =
    bar.get()(baz) {
        // do something
    }"#);
    t.assert_no_violations();
}

/// Issue 2450 - Given a chained method and a chain is followed by EOL comment that causes max line length to be exceeded then only report violation via max-line-length rule
#[test]
fn issue_2450_given_a_chained_method_and_a_chain_is_followed_by_eol_comment_that_causes_max_l() {
    let t = lint(ID, r#"// Max line length marker:                                #
val foo1 = "foo".filter { it.isUpperCase() }.lowercase() // Some comment
val foo2 =
    "foo"
        .filter { it.isUpperCase() } // Some longgggggggg comment
        .lowercase()"#).set_max_line_length();
    t.assert_no_violations();
}

/// Issue 2450 - Given a chained method and a chain contains an EOL comment that causes max line length to be exceeded then only report violation via max-line-length rule
#[test]
fn issue_2450_given_a_chained_method_and_a_chain_contains_an_eol_comment_that_causes_max_line() {
    let t = lint(ID, r#"// Max line length marker:                  #
val foo2 =
    "foo"
        .filter {
             it
                 .uppercase()  // Some comment
                 .isUpperCase()
        }.lowercase()"#).set_max_line_length();
    t.assert_no_violations();
}

/// Issue 2455 - Given a chained method including some simple reference expressions then do not wrap simple reference expressions
#[test]
fn issue_2455_given_a_chained_method_including_some_simple_reference_expressions_then_do_not_() {
    let t = lint(ID, r#"// Max line length marker:      #
fun buildBar(): Foo.Bar = Foo.Bar.builder().baz().baz.build()"#).set_max_line_length();
    t.assert_violations(&[(2, 34, "Expected newline before '.'"), (2, 44, "Expected newline before '.'"), (2, 50, "Expected newline before '.'"), (2, 54, "Expected newline before '.'")]);
}

/// Issue 2602 - Given a chained method starting with some nested reference expressions then do not wrap the reference expressions
#[test]
fn issue_2602_given_a_chained_method_starting_with_some_nested_reference_expressions_then_do_() {
    let t = lint(ID, r#"// Max line length marker:                        #
fun buildBar1(): Foo.Bar = Foo.Bar.builder().build()
fun buildBar2(): Foo.Bar = Foo.bar.Bar.builder().build()
fun buildBar3(): Foo.Bar = Foo.bar.bar.Bar.builder().build()"#).set_max_line_length();
    t.assert_violations(&[(2, 35, "Expected newline before '.'"), (2, 45, "Expected newline before '.'"), (3, 39, "Expected newline before '.'"), (3, 49, "Expected newline before '.'"), (4, 43, "Expected newline before '.'"), (4, 53, "Expected newline before '.'")]);
}

/// Given a chained method having some nested reference expressions after chained method call then do not wrap the reference expressions
#[test]
fn given_a_chained_method_having_some_nested_reference_expressions_after_chained_method_call_() {
    let t = lint(ID, r#"// Max line length marker:                        #
fun buildBar1(): Foo.Bar = Foo.baz().Bar.builder().build()
fun buildBar2(): Foo.Bar = Foo.baz().bar.Bar.builder().build()
fun buildBar3(): Foo.Bar = Foo.baz().bar.bar.Bar.builder().build()"#).set_max_line_length();
    t.assert_violations(&[(2, 31, "Expected newline before '.'"), (2, 37, "Expected newline before '.'"), (2, 41, "Expected newline before '.'"), (2, 51, "Expected newline before '.'"), (3, 31, "Expected newline before '.'"), (3, 37, "Expected newline before '.'"), (3, 45, "Expected newline before '.'"), (3, 55, "Expected newline before '.'"), (4, 31, "Expected newline before '.'"), (4, 37, "Expected newline before '.'"), (4, 49, "Expected newline before '.'"), (4, 59, "Expected newline before '.'")]);
}

/// Issue 2712 - Given some code having more chain operators than the default, but with ktlint_chain_method_rule_force_multiline_when_chain_operator_count_greater_or_equal_than unset
#[test]
fn issue_2712_given_some_code_having_more_chain_operators_than_the_default_but_with_ktlint_ch() {
    let t = lint(ID, r#"val foo = listOf(1, 2, 3).plus(4).plus(5).plus(6).plus(7).plus(8)"#).prop("forceMultilineWhenChainOperatorCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
}

// Not converted (cross-rule, parameterized or unsupported constructs):
//   - Issue 2452 - Given that the argument-list-wrapping rule is not loaded or not enabled (no assertion)
}
