//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ParameterListSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Settings from detekt-rules-ktlint-wrapper ParameterListSpacing.kt (detekt contributors;
//! Apache License 2.0): `maxLineLength`.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, max_line_length, remove, replace, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterListSpacing",
            rule_set: RULE_SET,
            description: "Ensure consistent spacing inside the parameter list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ParameterListSpacing { meta: meta.clone(), max_line_length: max_line_length(config) })
        },
    }
}

struct ParameterListSpacing {
    meta: RuleMeta,
    max_line_length: usize,
}

/// All findings are emitted while visiting the VALUE_PARAMETER_LIST (`list`).
fn remove_unexpected_white_space(ctx: &mut FileContext<'_>, list: NodeId, ws: NodeId) {
    let tree = ctx.tree;
    emit_with_fix(ctx, list, tree.start(ws), "Unexpected whitespace", || vec![remove(tree, ws)]);
}

fn replace_with_single_space(ctx: &mut FileContext<'_>, list: NodeId, ws: NodeId) {
    let tree = ctx.tree;
    emit_with_fix(ctx, list, tree.start(ws), "Expected a single space", || vec![replace(tree, ws, " ")]);
}

/// `addMissingWhiteSpaceAfterMe(node)` for a COLON or COMMA.
fn add_missing_white_space_after(ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
    let tree = ctx.tree;
    let message = format!("Whitespace after '{}' is missing", tree.node_text(node));
    emit_with_fix(ctx, list, tree.start(node), message, || vec![upsert_whitespace_after(tree, node, " ")]);
}

fn is_not_single_space(ctx: &FileContext<'_>, ws: NodeId) -> bool {
    ctx.tree.node_text(ws) != " "
}

impl ParameterListSpacing {
    fn visit_value_parameter_list(&self, ctx: &mut FileContext<'_>, list: NodeId) {
        let tree = ctx.tree;
        let count_value_parameters = tree.children(list).filter(|c| tree.kind(*c) == VALUE_PARAMETER).count();
        // `containsNoComments()` (comments are single tokens here, KDoc included)
        let contains_no_comments = !tree.children(list).any(|c| tree.is_part_of_comment(c));
        let mut value_parameter_count = 0;
        for el in tree.children(list) {
            match tree.kind(el) {
                WHITE_SPACE => {
                    let is_indent = tree.is_white_space_with_newline(el);
                    if count_value_parameters == 0 && contains_no_comments {
                        remove_unexpected_white_space(ctx, list, el);
                    } else if value_parameter_count == 0 && !is_indent {
                        // whitespace before first parameter; with comments it is left to the comment
                        // spacing rule which requires a whitespace before an EOL comment
                        if contains_no_comments {
                            remove_unexpected_white_space(ctx, list, el);
                        }
                    } else if value_parameter_count == count_value_parameters && !is_indent {
                        // whitespace after the last parameter (see above for comments)
                        if contains_no_comments {
                            remove_unexpected_white_space(ctx, list, el);
                        }
                    } else if tree.next_code_sibling(el).is_some_and(|s| tree.kind(s) == COMMA) {
                        // No whitespace between parameter name and comma allowed
                        remove_unexpected_white_space(ctx, list, el);
                    } else if !is_indent && is_not_single_space(ctx, el) {
                        // ktlint requires (and would crash otherwise) that the whitespace follows a
                        // comma; malformed lists are skipped instead.
                        if tree.prev_code_sibling(el).is_some_and(|s| tree.kind(s) == COMMA) {
                            replace_with_single_space(ctx, list, el);
                        }
                    }
                }
                COMMA => {
                    // Comma, except when it is the trailing comma, must be followed by whitespace
                    if tree.kt_next_leaf(el).is_some_and(|n| !tree.is_white_space(n) && tree.kind(n) != RPAR) {
                        add_missing_white_space_after(ctx, list, el);
                    }
                }
                VALUE_PARAMETER => {
                    value_parameter_count += 1;
                    self.visit_value_parameter(ctx, list, el);
                }
                _ => {}
            }
        }
    }

    fn visit_value_parameter(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        self.visit_modifier_list(ctx, list, node);
        self.remove_white_space_between_parameter_identifier_and_colon(ctx, list, node);
        self.fix_white_space_after_colon_in_parameter(ctx, list, node);
    }

    fn visit_modifier_list(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let Some(modifier_list) = tree.find_child(node, MODIFIER_LIST) else { return };
        // removeWhiteSpaceBetweenModifiersInList
        for ws in tree.children(modifier_list) {
            if tree.is_white_space(ws) {
                self.visit_white_space_after_modifier(ctx, list, ws);
            }
        }
        // removeWhiteSpaceBetweenModifierListAndParameterIdentifier
        if let Some(ws) = tree.next_sibling(modifier_list).filter(|n| tree.is_white_space(*n)) {
            self.visit_white_space_after_modifier(ctx, list, ws);
        }
    }

    fn visit_white_space_after_modifier(&self, ctx: &mut FileContext<'_>, list: NodeId, ws: NodeId) {
        let tree = ctx.tree;
        // Ignore when the modifier is an annotation which is placed on a separate line
        if tree.is_white_space_with_newline(ws) && self.preceding_modifier(ctx, ws).is_some_and(|m| tree.kind(m) == ANNOTATION_ENTRY) {
            return;
        }
        if is_not_single_space(ctx, ws) {
            replace_with_single_space(ctx, list, ws);
        }
    }

    /// `getPrecedingModifier()`.
    fn preceding_modifier(&self, ctx: &FileContext<'_>, ws: NodeId) -> Option<NodeId> {
        let tree = ctx.tree;
        let prev_code_sibling = tree.prev_code_sibling(ws)?;
        if tree.kind(prev_code_sibling) == MODIFIER_LIST {
            tree.last_child(prev_code_sibling)
        } else {
            Some(prev_code_sibling)
        }
    }

    fn remove_white_space_between_parameter_identifier_and_colon(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        if let Some(ws) = tree.find_child(node, COLON).and_then(|c| tree.kt_prev_leaf(c)).filter(|p| tree.is_white_space(*p)) {
            remove_unexpected_white_space(ctx, list, ws);
        }
    }

    fn fix_white_space_after_colon_in_parameter(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let Some(colon) = tree.find_child(node, COLON) else { return };
        let Some(ws) = tree.kt_next_leaf(colon).filter(|n| tree.is_white_space(*n)) else {
            add_missing_white_space_after(ctx, list, colon);
            return;
        };
        // `isTypeReferenceWithModifierList()`
        let type_reference_with_modifier_list =
            tree.find_child(node, TYPE_REFERENCE).is_some_and(|t| tree.find_child(t, MODIFIER_LIST).is_some());
        if type_reference_with_modifier_list && tree.is_white_space_with_newline(ws) {
            // Allow the type to be wrapped to the next line when it has a modifier:
            //   data class Foo(
            //       val bar:
            //           @FooBar("foobar")
            //           Bar,
            //   )
        } else if self.has_type_reference_which_does_not_fit_on_same_line_as_colon(ctx, ws) {
            // Allow the type to be wrapped to the next line when the type does not fit on same line
            // as colon:
            //   class Foo(
            //       val someReallyLongFieldNameUsedInMyClass:
            //           SomeReallyLongDependencyClass
            //   )
        } else if is_not_single_space(ctx, ws) {
            replace_with_single_space(ctx, list, ws);
        }
    }

    /// `hasTypeReferenceWhichDoesNotFitOnSameLineAsColon()` for the whitespace after the colon.
    fn has_type_reference_which_does_not_fit_on_same_line_as_colon(&self, ctx: &FileContext<'_>, ws: NodeId) -> bool {
        let tree = ctx.tree;
        if !tree.is_white_space_with_newline(ws) {
            return false;
        }
        let Some(type_reference) = tree.next_code_sibling(ws).filter(|s| tree.kind(*s) == TYPE_REFERENCE) else {
            return false;
        };
        let line_length = |node: NodeId| {
            let leaves = tree.leaves_on_line(node);
            tree.line_length(tree.drop_trailing_eol_comment(&leaves))
        };
        let text = tree.node_text(ws);
        let indent = text.rfind('\n').map_or(text, |i| &text[i + 1..]);
        // length of the previous line + single space before the type reference - indent before the
        // type reference + length of the line containing the type reference
        let length = line_length(ws) + 1 + line_length(type_reference) - utf16_len(indent);
        length > self.max_line_length
    }
}

impl Rule for ParameterListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &list in ctx.nodes(VALUE_PARAMETER_LIST) {
            self.visit_value_parameter_list(ctx, list);
        }
    }
}
