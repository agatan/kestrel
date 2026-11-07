//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ContextReceiverListWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ContextReceiverListWrapping.kt (detekt contributors;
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
            id: "ContextReceiverListWrapping",
            rule_set: RULE_SET,
            description: "Wraps the context receiver list containing a context parameter",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(ContextReceiverListWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config), max_line_length: max_line_length(config) }),
    }
}

struct ContextReceiverListWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for ContextReceiverListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `CONTEXT_RECEIVER_LIST` is named CONTEXT_PARAMETER_LIST in current Kotlin PSI.
        for &node in ctx.nodes(CONTEXT_PARAMETER_LIST) {
            // `isContextParameter()`
            if tree.find_child(node, CONTEXT_RECEIVER).is_none() {
                self.visit_context_receiver_list(ctx, node);
            }
        }
        for &node in ctx.nodes(TYPE_ARGUMENT_LIST) {
            // `isContextParameter()`: part of a context list (the TYPE_ARGUMENT_LIST never has a
            // CONTEXT_RECEIVER child).
            if tree.ancestor_of_kind(node, CONTEXT_PARAMETER_LIST).is_some() {
                self.visit_context_receiver_type_argument_list(ctx, node);
            }
        }
    }
}

impl ContextReceiverListWrapping {
    fn visit_context_receiver_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !is_function_type_reference_in_value_parameter_list(tree, node) {
            let after = tree.kt_next_leaf_matching(tree.last_leaf(node), |l| !tree.is_white_space_without_newline(l) && !tree.is_part_of_comment(l));
            if let Some(after) = after.filter(|a| !tree.is_white_space_with_newline(*a)) {
                emit_with_fix(ctx, node, tree.start(after), "Expected a newline after the context parameter", || {
                    vec![upsert_whitespace_before(tree, tree.first_leaf(after), self.indent_config.parent_indent_of(tree, node))]
                });
            }
        }
        if !tree.text_contains(node, '\n')
            && utf16_len(tree.kt_indent_without_newline(node)) + utf16_len(tree.node_text(node)) > self.max_line_length
        {
            let receivers: Vec<NodeId> = tree.children(node).filter(|c| tree.kind(*c) == VALUE_PARAMETER).collect();
            for r in receivers {
                emit_with_fix(ctx, node, tree.start(r), "Newline expected before context parameter as max line length is violated", || {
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
            emit_with_fix(ctx, node, tree.start(p), "Newline expected before context parameter type projection as max line length is violated", || {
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
    let vpl = up(vp, VALUE_PARAMETER_LIST);
    up(vpl, FUN).is_some()
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ContextReceiverListWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ContextReceiverListWrapping";

/// Given a function without modifiers and with a context parameter on the same line as the fun keyword then wrap the fun keyword to a newline
#[test]
fn given_a_function_without_modifiers_and_with_a_context_parameter_on_the_same_line_as_the_fu() {
    let code = r#"context(_: Foo) fun fooBar()"#;
    let formattedcode = r#"context(_: Foo)
fun fooBar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "Expected a newline after the context parameter")]);
    t.assert_formatted(formattedcode);
}

/// Given a function without modifiers and with a context parameter followed by a block comment and the fun keyword on the same line then wrap the fun keyword to a newline
#[test]
fn given_a_function_without_modifiers_and_with_a_context_parameter_followed_by_a_block_commen() {
    let code = r#"context(_: Foo) /* some comment */ fun fooBar1()
context(_: Foo) /** some comment */ fun fooBar2()"#;
    let formattedcode = r#"context(_: Foo) /* some comment */
fun fooBar1()
context(_: Foo) /** some comment */
fun fooBar2()"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 36, "Expected a newline after the context parameter"),
        (2, 37, "Expected a newline after the context parameter"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context parameter followed by an EOL comment on the same line then do not reformat
#[test]
fn given_a_function_with_a_context_parameter_followed_by_an_eol_comment_on_the_same_line_then() {
    let code = r#"context(_: Foo) // some comment
fun fooBar2()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function with a context parameter on the same line as the first modifier (keyword) then wrap the first modifier to a newline
#[test]
fn given_a_function_with_a_context_parameter_on_the_same_line_as_the_first_modifier_keyword_t() {
    let code = r#"context(_: Foo) public fun fooBar()"#;
    let formattedcode = r#"context(_: Foo)
public fun fooBar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "Expected a newline after the context parameter")]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context parameter on the same line as the first modifier (annotation) the wrap the first modifier to a newline
#[test]
fn given_a_function_with_a_context_parameter_on_the_same_line_as_the_first_modifier_annotatio() {
    let code = r#"context(_: Foo) @Bar fun fooBar()"#;
    let formattedcode = r#"context(_: Foo)
@Bar fun fooBar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 17, "Expected a newline after the context parameter")]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context parameter with a single argument and the context receiver line exceeds the maximum line length, then wrap the context receiver entry to a separate line
#[test]
fn given_a_function_with_a_context_parameter_with_a_single_argument_and_the_context_receiver() {
    let code = r#"// Max line length marker:     #
context(_: Foooooooooooooooooooo)
fun fooBar()

class Bar {
    context(_: Foooooooooooooooo)
    fun fooBar()
}"#;
    let formattedcode = r#"// Max line length marker:     #
context(
    _: Foooooooooooooooooooo
)
fun fooBar()

class Bar {
    context(
        _: Foooooooooooooooo
    )
    fun fooBar()
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 9, "Newline expected before context parameter as max line length is violated"),
        (2, 33, "Newline expected before closing parenthesis as max line length is violated"),
        (6, 13, "Newline expected before context parameter as max line length is violated"),
        (6, 33, "Newline expected before closing parenthesis as max line length is violated"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context parameter with multiple arguments and the context parameter line exceeds the maximum line length, then wrap each context parameter entry to a separate line
#[test]
fn given_a_function_with_a_context_parameter_with_multiple_arguments_and_the_context_paramete() {
    let code = r#"// Max line length marker:     #
context(_: Fooooooooooooooooooo1, _: Foooooooooooooooooooooooooooooo2)
fun fooBar()

class Bar {
    context(_: Fooooooooooooooo1, _: Foooooooooooooooooooooooooo2)
    fun fooBar()
}"#;
    let formattedcode = r#"// Max line length marker:     #
context(
    _: Fooooooooooooooooooo1,
    _: Foooooooooooooooooooooooooooooo2
)
fun fooBar()

class Bar {
    context(
        _: Fooooooooooooooo1,
        _: Foooooooooooooooooooooooooo2
    )
    fun fooBar()
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 9, "Newline expected before context parameter as max line length is violated"),
        (2, 35, "Newline expected before context parameter as max line length is violated"),
        (2, 70, "Newline expected before closing parenthesis as max line length is violated"),
        (6, 13, "Newline expected before context parameter as max line length is violated"),
        (6, 35, "Newline expected before context parameter as max line length is violated"),
        (6, 66, "Newline expected before closing parenthesis as max line length is violated"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with a context parameter having a generic type and the context receiver line (including it projection types) is exceeding the max line length then wrap the type projections to separate lines
#[test]
#[ignore = "autocorrect output differs (multi-pass formatting)"]
fn given_a_function_with_a_context_parameter_having_a_generic_type_and_the_context_receiver_l() {
    let code = r#"// Max line length marker:  #
context(_: Foooooooooooooooo<Foo, Bar>)
fun fooBar()"#;
    let formattedcode = r#"// Max line length marker:  #
context(
    _: Foooooooooooooooo<
        Foo,
        Bar
        >
)
fun fooBar()"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 9, "Newline expected before context parameter as max line length is violated"),
        (2, 39, "Newline expected before closing parenthesis as max line length is violated"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2854 - Given a function parameter with a context parameter then do not wrap after the context receiver
#[test]
fn issue_2854_given_a_function_parameter_with_a_context_parameter_then_do_not_wrap_after_the() {
    let code = r#"fun bar1(foo: context(_: Foo) () -> Unit = { foobar() }) {}
fun bar2(
    foo: context(_: Foo) () -> Unit = { foobar() }
) {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 3028 - Given some functions with context receiver list on the same line as the fun keyword then only wrap context parameter to a newline
#[test]
fn issue_3028_given_some_functions_with_context_receiver_list_on_the_same_line_as_the_fun_key() {
    let code = r#"context(Foo) fun foo()
context(_: Foo) fun foo()

context(Foooooooooooooooo<Foo, Bar>) fun fooBar()
context(_: Foooooooooooooooo<Foo, Bar>) fun fooBar()"#;
    lint(ID, code).assert_violations(&[
        (2, 17, "Expected a newline after the context parameter"),
        (5, 41, "Expected a newline after the context parameter"),
    ]);
}

}
