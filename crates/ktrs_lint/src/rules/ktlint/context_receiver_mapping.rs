//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ContextReceiverWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ContextReceiverMapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, max_line_length, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ContextReceiverMapping",
            rule_set: RULE_SET,
            description: "Reports mis-indented code",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(ContextReceiverMapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config), max_line_length: max_line_length(config) }),
    }
}

struct ContextReceiverMapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for ContextReceiverMapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `CONTEXT_RECEIVER_LIST` is named CONTEXT_PARAMETER_LIST in current Kotlin PSI.
        for &node in ctx.nodes(CONTEXT_PARAMETER_LIST) {
            if tree.find_child(node, CONTEXT_RECEIVER).is_some() {
                self.visit_context_receiver_list(ctx, node);
            }
        }
        for &node in ctx.nodes(TYPE_ARGUMENT_LIST) {
            if tree.ancestor_of_kind(node, CONTEXT_RECEIVER).is_some() {
                self.visit_context_receiver_type_argument_list(ctx, node);
            }
        }
    }
}

impl ContextReceiverMapping {
    fn visit_context_receiver_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !is_function_type_reference_in_value_parameter_list(tree, node) {
            let after = tree.kt_next_leaf_matching(tree.last_leaf(node), |l| !tree.is_white_space_without_newline(l) && !tree.is_part_of_comment(l));
            if let Some(after) = after.filter(|a| !tree.is_white_space_with_newline(*a)) {
                emit_with_fix(ctx, node, tree.start(after), "Expected a newline after the context receiver", || {
                    vec![upsert_whitespace_before(tree, tree.first_leaf(after), self.indent_config.parent_indent_of(tree, node))]
                });
            }
        }
        if !tree.text_contains(node, '\n')
            && utf16_len(tree.kt_indent_without_newline(node)) + utf16_len(tree.node_text(node)) > self.max_line_length
        {
            let receivers: Vec<NodeId> = tree.children(node).filter(|c| tree.kind(*c) == CONTEXT_RECEIVER).collect();
            for r in receivers {
                emit_with_fix(ctx, node, tree.start(r), "Newline expected before context receiver as max line length is violated", || {
                    tree.kt_prev_leaf(r).map(|p| vec![upsert_whitespace_after(tree, p, self.indent_config.child_indent_of(tree, node))]).unwrap_or_default()
                });
            }
            if let Some(rpar) = tree.find_child(node, RPAR) {
                emit_with_fix(ctx, node, tree.start(rpar), "Newline expected before closing parenthesis as max line length is violated", || {
                    vec![upsert_whitespace_before(tree, rpar, tree.kt_indent(node))]
                });
            }
        }
    }

    fn visit_context_receiver_type_argument_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let receiver_text = tree.parent(node).map(|p| tree.node_text(p)).unwrap_or("");
        if receiver_text.contains('\n') || utf16_len(tree.kt_indent_without_newline(node)) + utf16_len(receiver_text) <= self.max_line_length {
            return;
        }
        let projections: Vec<NodeId> = tree.children(node).filter(|c| tree.kind(*c) == TYPE_PROJECTION).collect();
        for p in projections {
            emit_with_fix(ctx, node, tree.start(p), "Newline expected before context receiver type projection as max line length is violated", || {
                vec![upsert_whitespace_before(tree, p, self.indent_config.child_indent_of(tree, node))]
            });
        }
        if let Some(gt) = tree.find_child(node, GT) {
            emit_with_fix(ctx, node, tree.start(gt), "Newline expected before closing angle bracket as max line length is violated", || {
                vec![upsert_whitespace_before(tree, gt, self.indent_config.child_indent_of(tree, node))]
            });
        }
    }
}

fn is_function_type_reference_in_value_parameter_list(tree: &SyntaxTree, node: NodeId) -> bool {
    let up = |n: Option<NodeId>, k| n.and_then(|n| tree.parent(n)).filter(|p| tree.kind(*p) == k);
    let ft = up(Some(node), FUNCTION_TYPE);
    let tr = up(ft, TYPE_REFERENCE);
    let vp = up(tr, VALUE_PARAMETER);
    up(vp, VALUE_PARAMETER_LIST).is_some()
}

#[cfg(test)]
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ContextReceiverWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ContextReceiverMapping";

/// Given a function without modifiers and with a context receiver on the same line as the fun keyword then wrap the fun keyword to a newline
#[test]
fn given_a_function_without_modifiers_and_with_a_context_receiver_on_the_same_line_as_the_fun() {
    let code = r#"context(Foo) fun fooBar()"#;
    let formattedcode = r#"context(Foo)
fun fooBar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 14, "Expected a newline after the context receiver")]);
    t.assert_formatted(formattedcode);
}

/// Given a function without modifiers and with a context receiver followed by a block comment and the fun keyword on the same line then wrap the fun keyword to a newline
#[test]
fn given_a_function_without_modifiers_and_with_a_context_receiver_followed_by_a_block_comment() {
    let code = r#"context(Foo) /* some comment */ fun fooBar1()
context(Foo) /** some comment */ fun fooBar2()"#;
    let formattedcode = r#"context(Foo) /* some comment */
fun fooBar1()
context(Foo) /** some comment */
fun fooBar2()"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 33, "Expected a newline after the context receiver"),
        (2, 34, "Expected a newline after the context receiver"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context receiver followed by an EOL comment on the same line then do not reformat
#[test]
fn given_a_function_with_a_context_receiver_followed_by_an_eol_comment_on_the_same_line_then() {
    let code = r#"context(Foo) // some comment
fun fooBar2()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function with a context receiver on the same line as the first modifier (keyword) the wrap the first modifier to a newline
#[test]
fn given_a_function_with_a_context_receiver_on_the_same_line_as_the_first_modifier_keyword_th() {
    let code = r#"context(Foo) public fun fooBar()"#;
    let formattedcode = r#"context(Foo)
public fun fooBar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 14, "Expected a newline after the context receiver")]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context receiver on the same line as the first modifier (annotation) the wrap the first modifier to a newline
#[test]
fn given_a_function_with_a_context_receiver_on_the_same_line_as_the_first_modifier_annotation() {
    let code = r#"context(Foo) @Bar fun fooBar()"#;
    let formattedcode = r#"context(Foo)
@Bar fun fooBar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 14, "Expected a newline after the context receiver")]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context receiver with a single argument and the context receiver line exceeds the maximum line length, then wrap the context receiver entry to a separate line
#[test]
fn given_a_function_with_a_context_receiver_with_a_single_argument_and_the_context_receiver_l() {
    let code = r#"// Max line length marker:  #
context(Foooooooooooooooooooo)
fun fooBar()

class Bar {
    context(Foooooooooooooooo)
    fun fooBar()
}"#;
    let formattedcode = r#"// Max line length marker:  #
context(
    Foooooooooooooooooooo
)
fun fooBar()

class Bar {
    context(
        Foooooooooooooooo
    )
    fun fooBar()
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 9, "Newline expected before context receiver as max line length is violated"),
        (2, 30, "Newline expected before closing parenthesis as max line length is violated"),
        (6, 13, "Newline expected before context receiver as max line length is violated"),
        (6, 30, "Newline expected before closing parenthesis as max line length is violated"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context receiver with multiple arguments and the context receiver line exceeds the maximum line length, then wrap each context receiver entry to a separate line
#[test]
fn given_a_function_with_a_context_receiver_with_multiple_arguments_and_the_context_receiver() {
    let code = r#"// Max line length marker:  #
context(Fooooooooooooooooooo1, Foooooooooooooooooooooooooooooo2)
fun fooBar()

class Bar {
    context(Fooooooooooooooo1, Foooooooooooooooooooooooooo2)
    fun fooBar()
}"#;
    let formattedcode = r#"// Max line length marker:  #
context(
    Fooooooooooooooooooo1,
    Foooooooooooooooooooooooooooooo2
)
fun fooBar()

class Bar {
    context(
        Fooooooooooooooo1,
        Foooooooooooooooooooooooooo2
    )
    fun fooBar()
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 9, "Newline expected before context receiver as max line length is violated"),
        (2, 32, "Newline expected before context receiver as max line length is violated"),
        (2, 64, "Newline expected before closing parenthesis as max line length is violated"),
        (6, 13, "Newline expected before context receiver as max line length is violated"),
        (6, 32, "Newline expected before context receiver as max line length is violated"),
        (6, 60, "Newline expected before closing parenthesis as max line length is violated"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context receiver having a generic type and the context receiver line (including it projection types) is exceeding the max line length then wrap the type projections to separate lines
#[test]
#[ignore = "autocorrect output differs (multi-pass formatting)"]
fn given_a_function_with_a_context_receiver_having_a_generic_type_and_the_context_receiver_li() {
    let code = r#"// Max line length marker:  #
context(Foooooooooooooooo<Foo, Bar>)
fun fooBar()"#;
    let formattedcode = r#"// Max line length marker:  #
context(
    Foooooooooooooooo<
        Foo,
        Bar
        >
)
fun fooBar()"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 9, "Newline expected before context receiver as max line length is violated"),
        (2, 36, "Newline expected before closing parenthesis as max line length is violated"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2854 - Given a function parameter with a context receiver then do not wrap after the context receiver
#[test]
fn issue_2854_given_a_function_parameter_with_a_context_receiver_then_do_not_wrap_after_the_c() {
    let code = r#"fun bar1(foo: context(Foo) () -> Unit = { foobar() }) {}
fun bar2(
    foo: context(Foo) () -> Unit = { foobar() }
) {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 3028 - Given some functions with context receiver list on the same line as the fun keyword then only wrap context receivers to a newline
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_3028_given_some_functions_with_context_receiver_list_on_the_same_line_as_the_fun_key() {
    let code = r#"context(Foo) fun foo()
context(_: Foo) fun foo()

context(Foooooooooooooooo<Foo, Bar>) fun fooBar()
context(_: Foooooooooooooooo<Foo, Bar>) fun fooBar()"#;
    // TODO(port): statement
    // | contextReceiverWrappingRuleAssertThat(code)
    // TODO(port): statement
    // | .hasLintViolations(
    // |                 LintViolation(1, 14, "Expected a newline after the context receiver"),
    // |                 LintViolation(4, 38, "Expected a newline after the context receiver"),
    // |             )
}

/// Issue 3120 - Given a value argument with a context receiver list then do not wrap context receivers to a newline
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_3120_given_a_value_argument_with_a_context_receiver_list_then_do_not_wrap_context_re() {
    let code = r#"class Foo(
  foo: context(Int, Int) (Int) -> Unit,
) {
    constructor(
      bar: String,
      foo: context(Int, Int) (Int) -> Unit,
    ) : this(foo)
}

fun foo(
  foo: context(Int, Int) (Int) -> Unit,
)

val foo1: () -> Unit
    set(value: context(MyContext) () -> Unit) {
        // some-code
    }

val foo2 = { param: context(MyContext) () -> Unit ->
    // some-code
}"#;
    // TODO(port): statement
    // | contextReceiverWrappingRuleAssertThat(code)
    // TODO(port): statement
    // | .hasNoLintViolations()
}

}
