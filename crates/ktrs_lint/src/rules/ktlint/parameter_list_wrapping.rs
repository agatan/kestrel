//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ParameterListWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` / `maxLineLength` properties from detekt-rules-ktlint-wrapper
//! ParameterListWrapping.kt (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{
    code_style, emit, emit_with_fix, insert_at, max_line_length, remove, replace, upsert_whitespace_after,
    upsert_whitespace_before, CodeStyle, IndentConfig, RULE_SET,
};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterListWrapping",
            rule_set: RULE_SET,
            description: "Detects mis-aligned parameter lists",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ParameterListWrapping {
                meta: meta.clone(),
                code_style: code_style(config),
                indent_config: IndentConfig::from_config(config),
                max_line_length: max_line_length(config),
            })
        },
    }
}

struct ParameterListWrapping {
    meta: RuleMeta,
    code_style: CodeStyle,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for ParameterListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(NULLABLE_TYPE) {
            self.visit_nullable_type(ctx, node);
        }
        for &node in ctx.nodes(VALUE_PARAMETER_LIST) {
            self.visit_parameter_list(ctx, node);
        }
    }
}

impl ParameterListWrapping {
    fn visit_nullable_type(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // skip when max line length is not exceeded
        if tree.kt_column(node) - 1 + utf16_len(tree.node_text(node)) <= self.max_line_length {
            return;
        }
        if !is_function_type_with_non_empty_value_parameter_list(tree, node) {
            return;
        }
        if let Some(lpar) = tree.find_child(node, LPAR) {
            if !tree.kt_next_leaf(lpar).is_some_and(|l| tree.is_white_space_with_newline(l)) {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(lpar) + 1,
                    "Expected new line before function type as it does not fit on a single line",
                    || vec![upsert_whitespace_after(tree, lpar, self.indent_config.child_indent_of(tree, node))],
                );
            }
        }
        if let Some(rpar) = tree.find_child(node, RPAR) {
            if !tree.kt_prev_leaf(rpar).is_some_and(|l| tree.is_white_space_with_newline(l)) {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(rpar),
                    "Expected new line after function type as it does not fit on a single line",
                    || vec![upsert_whitespace_before(tree, rpar, self.indent_config.parent_indent_of(tree, node))],
                );
            }
        }
    }

    fn need_to_wrap_parameter_list(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let ktlint_official = self.code_style == CodeStyle::KtlintOfficial;
        if has_no_parameters(tree, node) {
            false
        } else if !ktlint_official && is_part_of_function_literal(tree, node) {
            false
        } else if ktlint_official && contains_annotated_parameter(tree, node) {
            true
        } else if ktlint_official
            && is_part_of_function_literal_starting_on_same_line_as_closing_parenthesis_of_preceding_reference_expression(
                tree, node,
            )
        {
            false
        } else {
            tree.text_contains(node, '\n') || self.is_on_line_exceeding_max_line_length(tree, node)
        }
    }

    fn visit_parameter_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if is_preceded_by_comment(tree, node) {
            emit(ctx, node, tree.start(node), "Parameter list should not be preceded by a comment");
        } else if self.need_to_wrap_parameter_list(tree, node) {
            for child in tree.children(node) {
                self.wrap_parameter_in_list(ctx, node, child);
            }
        }
    }

    fn intended_indent(&self, tree: &SyntaxTree, list: NodeId, child: NodeId) -> String {
        // `isFunWithTypeParameterListInFront()` checks `elementType == FUN` on the parameter list
        // itself and hence never applies: the indent level fix is 0.
        let indent_level_fix = usize::from(tree.kind(child) == VALUE_PARAMETER);
        let indent_level = self.indent_config.indent_level_from(tree.kt_indent_without_newline(list)) + indent_level_fix;
        let mut s = String::from("\n");
        s.push_str(&self.indent_config.indent().repeat(indent_level));
        s
    }

    fn wrap_parameter_in_list(&self, ctx: &mut FileContext<'_>, list: NodeId, child: NodeId) {
        let tree = ctx.tree;
        match tree.kind(child) {
            LPAR => {
                if tree.parent(list).is_some_and(|p| tree.kind(p) == FUNCTION_TYPE) {
                    return;
                }
                if let Some(whitespace) = tree.kt_prev_leaf(list).filter(|l| tree.is_white_space_with_newline(*l)) {
                    emit_with_fix(ctx, list, tree.start(child), "Unnecessary newline before \"(\"", || {
                        vec![remove(tree, whitespace)]
                    });
                }
            }
            VALUE_PARAMETER | RPAR => {
                // aiming for
                // ... LPAR
                // <line indent + indentSize> VALUE_PARAMETER...
                // <line indent> RPAR
                let message =
                    if tree.kind(child) == VALUE_PARAMETER { "Parameter should start on a newline" } else { "Missing newline before \")\"" };
                match tree.kt_prev_leaf(child) {
                    // The current child is already wrapped to a new line. Checking and fixing the
                    // correct size of the indent is the responsibility of the IndentationRule.
                    Some(p) if tree.is_white_space_with_newline(p) => {}
                    // The current child needs to be wrapped to a newline.
                    Some(p) if tree.is_white_space(p) => {
                        emit_with_fix(ctx, list, tree.start(child), message, || {
                            vec![replace(tree, p, self.intended_indent(tree, list, child))]
                        });
                    }
                    // Insert a new whitespace element in order to wrap the current child to a new line.
                    _ => {
                        emit_with_fix(ctx, list, tree.start(child), message, || {
                            vec![insert_at(tree.start(child), self.intended_indent(tree, list, child))]
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn is_on_line_exceeding_max_line_length(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let stop_leaf =
            tree.kt_next_leaf_matching(node, |l| tree.is_white_space_with_newline(l)).and_then(|l| tree.kt_next_leaf(l));
        let leaves = tree.leaves_on_line(node);
        let mut line_content = String::new();
        for &l in tree.drop_trailing_eol_comment(&leaves) {
            if tree.kt_prev_leaf(l) == stop_leaf {
                break;
            }
            line_content.push_str(tree.node_text(l));
        }
        // `.substringAfter('\n').substringBefore('\n')`
        let after = match line_content.find('\n') {
            Some(i) => &line_content[i + 1..],
            None => &line_content[..],
        };
        let line = after.split('\n').next().unwrap_or("");
        utf16_len(line) > self.max_line_length
    }
}

fn is_function_type_with_non_empty_value_parameter_list(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.find_child(node, FUNCTION_TYPE)
        .and_then(|f| tree.find_child(f, VALUE_PARAMETER_LIST))
        .and_then(|l| tree.find_child(l, VALUE_PARAMETER))
        .is_some()
}

fn has_no_parameters(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.first_child(node).and_then(|f| tree.next_sibling(f)).is_some_and(|s| tree.kind(s) == RPAR)
}

fn is_part_of_function_literal(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL)
}

fn is_part_of_function_literal_starting_on_same_line_as_closing_parenthesis_of_preceding_reference_expression(
    tree: &SyntaxTree,
    node: NodeId,
) -> bool {
    let start_of_function_literal = tree.first_child_leaf_or_self(node);
    tree.parent(node)
        .filter(|p| tree.kind(*p) == FUNCTION_LITERAL)
        .and_then(|p| tree.kt_prev_code_leaf(p))
        .filter(|l| tree.parent(*l).is_some_and(|p| tree.kind(p) == VALUE_ARGUMENT_LIST))
        .filter(|l| tree.parent(*l).and_then(|p| tree.parent(p)).is_some_and(|gp| tree.kind(gp) == CALL_EXPRESSION))
        .is_some_and(|l| {
            !tree
                .leaves_after(l)
                .take_while(|x| *x != start_of_function_literal)
                .any(|x| tree.is_white_space_with_newline(x))
        })
}

fn contains_annotated_parameter(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).filter(|c| tree.kind(*c) == VALUE_PARAMETER).any(|p| {
        tree.find_child(p, MODIFIER_LIST).is_some_and(|ml| tree.children(ml).any(|c| tree.kind(c) == ANNOTATION_ENTRY))
    })
}

/// `isPrecededByComment`: the leaf before the closest preceding non-whitespace leaf is a comment.
fn is_preceded_by_comment(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_prev_leaf_matching(node, |l| !tree.is_white_space(l))
        .and_then(|l| tree.kt_prev_leaf(l))
        .is_some_and(|l| tree.is_part_of_comment(l))
}
