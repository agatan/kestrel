//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/WrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` / `maxLineLength` properties from detekt-rules-ktlint-wrapper
//! Wrapping.kt (detekt contributors; Apache License 2.0).
//!
//! In lint mode the tree is never modified, so the before/after visits of ktlint can be replaced
//! by independent passes over the node kinds of interest.

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree, TokenSet};

use super::common::{
    emit_with_fix, insert_at, max_line_length, upsert_whitespace_after, upsert_whitespace_before, IndentConfig,
    MAX_LINE_LENGTH_OFF, RULE_SET,
};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Wrapping",
            rule_set: RULE_SET,
            description: "Reports missing newlines (e.g. between parentheses of a multi-line function call",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(Wrapping {
                meta: meta.clone(),
                indent_config: IndentConfig::from_config(config),
                max_line_length: max_line_length(config),
            })
        },
    }
}

/// Offset of ktlint's `node.startOffset - 1` (the character before `node`), as a byte offset on a
/// character boundary.
pub(super) fn offset_before(tree: &SyntaxTree, node: NodeId) -> u32 {
    let text = tree.text();
    let mut o = tree.start(node).saturating_sub(1) as usize;
    while o > 0 && !text.is_char_boundary(o) {
        o -= 1;
    }
    o as u32
}

const LTOKEN_SET: TokenSet = TokenSet::new(&[LPAR, LBRACE, LBRACKET, LT]);

/// `MATCHING_RTOKEN_MAP`.
fn matching_rtoken(kind: SyntaxKind) -> Option<SyntaxKind> {
    match kind {
        LPAR => Some(RPAR),
        LBRACE => Some(RBRACE),
        LBRACKET => Some(RBRACKET),
        LT => Some(GT),
        _ => None,
    }
}

struct Wrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for Wrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(BLOCK) {
            self.before_visit_block(ctx, node);
            self.after_visit_block(ctx, node);
        }
        for kind in [LPAR, LBRACKET] {
            for &node in ctx.nodes(kind) {
                self.rearrange_block(ctx, node);
            }
        }
        for &node in ctx.nodes(SUPER_TYPE_LIST) {
            self.rearrange_super_type_list(ctx, node);
        }
        for kind in [VALUE_PARAMETER_LIST, VALUE_ARGUMENT_LIST] {
            for &node in ctx.nodes(kind) {
                self.rearrange_value_list(ctx, node);
            }
        }
        for kind in [TYPE_ARGUMENT_LIST, TYPE_PARAMETER_LIST] {
            for &node in ctx.nodes(kind) {
                self.rearrange_type_argument_list(ctx, node);
            }
        }
        for &node in ctx.nodes(ARROW) {
            self.rearrange_arrow(ctx, node);
        }
        for &node in ctx.nodes(CLOSING_QUOTE) {
            rearrange_closing_quote(ctx, node);
        }
    }
}

impl Wrapping {
    fn before_visit_block(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let Some(lbrace) = get_start_of_block(tree, node).filter(|n| tree.kind(*n) == LBRACE) else {
            return;
        };
        if followed_by_newline(tree, lbrace)
            || followed_by_eol_comment(tree, lbrace)
            || followed_by_function_literal_parameter_list(tree, lbrace)
            || tree.is_part_of(lbrace, LONG_STRING_TEMPLATE_ENTRY)
        {
            // String template inside raw string literal may exceed the maximum line length
            return;
        }

        if tree.kind(tree.first_child_leaf_or_self(node)) != EOL_COMMENT {
            if let Some(rbrace) = get_end_of_block(tree, node).filter(|n| tree.kind(*n) == RBRACE) {
                if tree.has_newline_in_closed_range(lbrace, rbrace) {
                    self.require_newline_after_leaf(ctx, node, lbrace, None);
                }
            }
        }

        if self.max_line_length != MAX_LINE_LENGTH_OFF {
            let length_until_begin_of_line: usize = tree
                .leaves_before(node)
                .take_while(|l| !tree.is_white_space_with_newline(*l))
                .map(|l| utf16_len(tree.node_text(l)))
                .sum();
            let length_until_end_of_line: usize = tree
                .leaves_forwards_including_self(tree.first_child_leaf_or_self(node))
                .take_while(|l| !tree.is_white_space_with_newline(*l))
                .map(|l| utf16_len(tree.node_text(l)))
                .sum();
            if length_until_begin_of_line + length_until_end_of_line > self.max_line_length {
                self.require_newline_after_leaf(ctx, node, lbrace, None);
            }
        }
    }

    /// `afterVisitChildNodes` for a BLOCK.
    fn after_visit_block(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let Some(lbrace) = get_start_of_block(tree, node).filter(|n| tree.kind(*n) == LBRACE) else {
            return;
        };
        let rbrace = get_end_of_block(tree, node)
            .filter(|n| tree.kind(*n) == RBRACE)
            .filter(|n| !is_preceded_by_newline(tree, *n));
        if let Some(rbrace) = rbrace {
            if tree.has_newline_in_closed_range(lbrace, rbrace) {
                let indent = self.indent_config.parent_indent_of(tree, node);
                self.require_newline_before_leaf(ctx, node, rbrace, indent);
            }
        }
    }

    /// `rearrangeBlock` for LPAR / LBRACKET.
    fn rearrange_block(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let Some(closing_element_type) = matching_rtoken(tree.kind(node)) else {
            return;
        };
        let mut newline_in_between = false;
        let mut parameter_list_in_between = false;
        let mut number_of_args = 0;
        let mut first_arg: Option<NodeId> = None;
        // matching ), ] or }
        let mut closing_element = None;
        let mut cur = tree.next_sibling(node);
        while let Some(it) = cur {
            let is_value_argument = tree.kind(it) == VALUE_ARGUMENT;
            let has_line_break =
                if is_value_argument { has_line_break(tree, it, &[LAMBDA_EXPRESSION, FUN]) } else { has_line_break(tree, it, &[]) };
            newline_in_between = newline_in_between || has_line_break;
            parameter_list_in_between = parameter_list_in_between || tree.kind(it) == VALUE_PARAMETER_LIST;
            if is_value_argument {
                number_of_args += 1;
                first_arg = Some(it);
            }
            if tree.kind(it) == closing_element_type {
                closing_element = Some(it);
                break;
            }
            cur = tree.next_sibling(it);
        }
        // ktlint asserts that the closing element exists (`!!`); it can be absent in malformed code.
        let Some(closing_element) = closing_element else {
            return;
        };
        if !newline_in_between
            // keep { p ->
            // }
            || (tree.kind(node) == LBRACE && parameter_list_in_between)
            // keep ({
            // }) and (object : C {
            // })
            || (number_of_args == 1
                && first_arg
                    .and_then(|a| tree.first_child(a))
                    .is_some_and(|c| matches!(tree.kind(c), OBJECT_LITERAL | LAMBDA_EXPRESSION)))
        {
            return;
        }
        if is_part_of_for_loop_condition_with_multiline_expression(tree, node) {
            // keep:
            // for (foo in listOf(
            //     "foo-1",
            //     "foo-2"
            // )) { ... }
            return;
        }
        let after_node = tree.kt_next_code_leaf(node).and_then(|l| {
            // Skip comments, whitespace, and empty nodes
            tree.kt_prev_leaf_matching(l, |p| {
                !tree.is_part_of_comment(p) && !tree.is_white_space_without_newline(p) && tree.text_len(p) > 0
            })
        });
        if !after_node.is_some_and(|l| tree.is_white_space_with_newline(l))
            // IDEA quirk:
            // if (true &&
            //     true
            // ) {
            // }
            && tree.next_sibling(node).is_none_or(|s| tree.kind(s) != CONDITION)
        {
            self.require_newline_after_leaf(ctx, node, node, None);
        }
        if !is_preceded_by_newline(tree, closing_element) {
            let indent = self.indent_config.parent_indent_of(tree, node);
            self.require_newline_before_leaf(ctx, node, closing_element, indent);
        }
    }

    fn rearrange_super_type_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !tree.text_contains(node, '\n') {
            return;
        }
        // `KtSuperTypeList.entries`
        let mut entries = 0;
        let mut last_entry_kind = None;
        let mut all_but_last_are_super_type_entries = true;
        for c in tree.children(node) {
            let k = tree.kind(c);
            if matches!(k, SUPER_TYPE_ENTRY | SUPER_TYPE_CALL_ENTRY | DELEGATED_SUPER_TYPE_ENTRY) {
                if let Some(prev) = last_entry_kind {
                    all_but_last_are_super_type_entries &= prev == SUPER_TYPE_ENTRY;
                }
                last_entry_kind = Some(k);
                entries += 1;
            }
        }
        // e.g.
        //
        // class A : B, C,
        //     D
        // or
        // class A : B, C({
        // }), D
        //
        // but not
        //
        // class A : B, C, D({
        // })
        if entries <= 1 || (all_but_last_are_super_type_entries && last_entry_kind == Some(SUPER_TYPE_CALL_ENTRY)) {
            return;
        }
        // put space after :
        if !is_preceded_by_newline(tree, node) {
            // ktlint asserts the colon exists (`!!`).
            if let Some(colon) = tree.kt_prev_code_leaf(node) {
                if !is_preceded_by_newline(tree, colon)
                    && tree.kt_prev_code_leaf(colon).is_none_or(|p| tree.kind(p) != RPAR || !is_preceded_by_newline(tree, p))
                {
                    self.require_newline_after_leaf(ctx, node, colon, None);
                }
            }
        }
        // put entries on separate lines
        for c in tree.children(node) {
            if tree.kind(c) == COMMA
                && !tree.next_sibling(c).is_some_and(|s| tree.is_white_space_with_newline(s))
                && !is_followed_by_comment_on_same_line(tree, c)
            {
                let indent = tree.kt_indent(node);
                self.require_newline_after_leaf(ctx, node, c, Some(indent));
            }
        }
    }

    fn rearrange_value_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // `c.prevSibling { !it.isWhiteSpace20 }`, tracked while iterating forward.
        let mut prev_non_whitespace: Option<NodeId> = None;
        for c in tree.children(node) {
            let prev_sibling = prev_non_whitespace;
            if !tree.is_white_space(c) {
                prev_non_whitespace = Some(c);
            }
            let has_line_break = match tree.kind(c) {
                VALUE_ARGUMENT => has_line_break(tree, c, &[LAMBDA_EXPRESSION, FUN]),
                VALUE_PARAMETER | ANNOTATION => has_line_break(tree, c, &[]),
                _ => false,
            };
            if !has_line_break {
                continue;
            }
            // rearrange
            //
            // a, b, value(
            // ), c, d
            //
            // to
            //
            // a, b,
            // value(
            // ),
            // c, d

            // insert \n in front of multi-line value
            if let Some(prev_sibling) = prev_sibling {
                if tree.kind(prev_sibling) == COMMA
                    && !tree.next_sibling(prev_sibling).is_some_and(|s| tree.is_white_space_with_newline(s))
                {
                    self.require_newline_after_leaf(ctx, node, prev_sibling, None);
                }
            }
            // insert \n after multi-line value
            let next_sibling = tree.next_sibling_matching(c, |s| !tree.is_white_space(s));
            let has_destructuring_declaration_as_last_value_parameter = is_last_value_parameter(tree, c)
                && tree.first_child(c).is_some_and(|f| tree.kind(f) == DESTRUCTURING_DECLARATION);
            if let Some(next_sibling) = next_sibling {
                let after_comma = tree.next_sibling(next_sibling);
                if tree.kind(next_sibling) == COMMA
                    && !has_destructuring_declaration_as_last_value_parameter
                    && !after_comma.is_some_and(|s| tree.is_white_space_with_newline(s))
                    // value(
                    // ), // a comment
                    // c, d
                    && after_comma.and_then(|s| tree.next_sibling(s)).is_none_or(|s| !tree.is_part_of_comment(s))
                {
                    self.require_newline_after_leaf(ctx, node, next_sibling, None);
                }
            }
        }
    }

    fn rearrange_type_argument_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !tree.text_contains(node, '\n') {
            return;
        }
        // `prevSibling { !it.isPartOfComment20 }`, tracked while iterating forward.
        let mut prev_non_comment: Option<NodeId> = None;
        for c in tree.children(node) {
            let prev_sibling = prev_non_comment;
            if !tree.is_part_of_comment(c) {
                prev_non_comment = Some(c);
            }
            match tree.kind(c) {
                // Each type projection must be preceded with a whitespace containing a newline
                TYPE_PROJECTION | TYPE_PARAMETER => {
                    if prev_sibling.is_some_and(|p| tree.kind(p) == LT || tree.is_white_space_without_newline(p)) {
                        emit_with_fix(
                            ctx,
                            node,
                            tree.start(c),
                            format!("A newline was expected before '{}'", tree.node_text(c)),
                            || vec![upsert_whitespace_before(tree, c, self.indent_config.sibling_indent_of(tree, node))],
                        );
                    }
                }
                // After the last type projection a whitespace containing a newline must exist
                // (`findChildByType(GT)`: only the first GT).
                GT => {
                    if !prev_sibling.is_some_and(|p| tree.is_white_space_with_newline(p)) {
                        emit_with_fix(
                            ctx,
                            node,
                            tree.start(c),
                            format!("A newline was expected before '{}'", tree.node_text(c)),
                            || vec![upsert_whitespace_before(tree, c, self.indent_config.sibling_indent_of(tree, node))],
                        );
                    }
                    break;
                }
                _ => {}
            }
        }
    }

    fn rearrange_arrow(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let Some(parent) = tree.parent(node) else {
            return;
        };
        let parent_kind = tree.kind(parent);
        if
        // check
        // `{ p -> ... }`
        // and
        // `when { m -> ... }`
        // only
        (parent_kind != FUNCTION_LITERAL && parent_kind != WHEN_ENTRY)
            // ... and only if expression after -> spans multiple lines
            || !tree.text_contains(parent, '\n')
            // permit
            // when {
            //     m -> 0 + d({
            //     })
            // }
            || (parent_kind == WHEN_ENTRY && must_be_followed_by_newline(tree, node))
            // permit
            // when (this) {
            //     in 0x1F600..0x1F64F, // Emoticons
            //     0x200D // Zero-width Joiner
            //     -> true
            // }
            || (parent_kind == WHEN_ENTRY && is_preceded_by_newline(tree, node))
        {
            return;
        }
        if !tree.kt_next_code_leaf(node).and_then(|l| tree.kt_prev_leaf(l)).is_some_and(|l| tree.is_white_space_with_newline(l)) {
            self.require_newline_after_leaf(ctx, node, node, None);
        }
        let Some(r) = tree.next_sibling_matching(node, |s| tree.kind(s) == RBRACE) else {
            return;
        };
        if !is_preceded_by_newline(tree, r) {
            let indent = tree.kt_indent(node);
            self.require_newline_before_leaf(ctx, node, r, indent);
        }
    }

    /// `requireNewlineBeforeLeaf(node, emit, indent)`; `visited` is the node being visited.
    fn require_newline_before_leaf(&self, ctx: &mut FileContext<'_>, visited: NodeId, node: NodeId, indent: String) {
        let tree = ctx.tree;
        let offset = offset_before(tree, node);
        emit_with_fix(ctx, visited, offset, format!("Missing newline before \"{}\"", tree.node_text(node)), || {
            vec![upsert_whitespace_before(tree, node, indent)]
        });
    }

    /// `requireNewlineAfterLeaf(nodeAfterWhichNewlineIsRequired, emit, indent)`.
    fn require_newline_after_leaf(&self, ctx: &mut FileContext<'_>, visited: NodeId, node: NodeId, indent: Option<String>) {
        let tree = ctx.tree;
        emit_with_fix(ctx, visited, tree.start(node) + 1, format!("Missing newline after \"{}\"", tree.node_text(node)), || {
            let indent = indent.unwrap_or_else(|| self.indent_config.child_indent_of(tree, node));
            vec![upsert_whitespace_after(tree, node, indent)]
        });
    }
}

fn rearrange_closing_quote(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let Some(template) = tree.parent(node).filter(|p| tree.kind(*p) == STRING_TEMPLATE) else {
        return;
    };
    if !is_multi_line(tree, template) || !(is_followed_by(tree, template, "trimIndent()") || is_followed_by(tree, template, "trimMargin()"))
    {
        return;
    }
    // `node.prevSibling20?.text.isNullOrBlank()`
    let Some(prev) = tree.prev_sibling(node) else {
        return;
    };
    if tree.node_text(prev).chars().all(char::is_whitespace) {
        return;
    }
    // rewriting
    // """
    //     text
    // _""".trimIndent()
    // to
    // """
    //     text
    // _
    // """.trimIndent()
    emit_with_fix(ctx, node, tree.start(node), "Missing newline before \"\"\"", || vec![insert_at(tree.start(node), "\n")]);
}

/// `KtStringTemplateExpression.isMultiLine()`: a literal entry consisting of a single newline.
fn is_multi_line(tree: &SyntaxTree, template: NodeId) -> bool {
    tree.children(template).any(|c| tree.kind(c) == LITERAL_STRING_TEMPLATE_ENTRY && tree.node_text(c) == "\n")
}

fn is_followed_by(tree: &SyntaxTree, template: NodeId, call_expression_name: &str) -> bool {
    tree.next_sibling_matching(template, |s| tree.kind(s) != DOT)
        .is_some_and(|s| tree.kind(s) == CALL_EXPRESSION && tree.node_text(s) == call_expression_name)
}

/// `hasLineBreak(vararg ignoreElementTypes)`.
fn has_line_break(tree: &SyntaxTree, node: NodeId, ignore_element_types: &[SyntaxKind]) -> bool {
    if tree.is_white_space_with_newline(node) {
        return true;
    }
    if ignore_element_types.is_empty() {
        tree.text_contains(node, '\n')
    } else {
        !ignore_element_types.contains(&tree.kind(node))
            && tree
                .children(node)
                .any(|c| tree.text_contains(c, '\n') && !ignore_element_types.contains(&tree.kind(c)))
    }
}

fn is_last_value_parameter(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == VALUE_PARAMETER && tree.next_sibling_matching(node, |s| tree.kind(s) == VALUE_PARAMETER).is_none()
}

fn is_followed_by_comment_on_same_line(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_next_leaf_matching(node, |l| !tree.is_white_space_without_newline(l)).is_some_and(|l| tree.is_part_of_comment(l))
}

/// `mustBeFollowedByNewline`: find the last token before the newline; if it opens a bracket, the
/// matching closing token must be a sibling of it.
fn must_be_followed_by_newline(tree: &SyntaxTree, node: NodeId) -> bool {
    let next_code_sibling = tree.next_code_sibling(node); // e.g. BINARY_EXPRESSION
    let mut l_token = next_code_sibling
        .and_then(|s| tree.kt_next_leaf_matching(s, |l| tree.is_white_space_with_newline(l)))
        .and_then(|l| tree.kt_prev_code_leaf(l));
    if let Some(l) = l_token.filter(|l| !LTOKEN_SET.contains(tree.kind(*l))) {
        // special cases:
        // x = y.f({ z ->
        // })
        // x = y.f(0, 1,
        // 2, 3)
        l_token = tree.kt_prev_leaf_matching(l, |p| LTOKEN_SET.contains(tree.kind(p)) || p == node);
    }
    if let Some(l) = l_token {
        if let Some(r_element_type) = matching_rtoken(tree.kind(l)) {
            let r_token = tree.next_sibling_matching(l, |s| tree.kind(s) == r_element_type);
            return r_token.is_some_and(|r| tree.parent(r) == tree.parent(l));
        }
    }
    next_code_sibling.is_some_and(|s| !tree.text_contains(s, '\n'))
}

/// `isPartOfForLoopConditionWithMultilineExpression`.
fn is_part_of_for_loop_condition_with_multiline_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    let Some(parent) = tree.parent(node).filter(|p| tree.kind(*p) == FOR) else {
        return false;
    };
    let lpar = if tree.kind(node) == LPAR {
        node
    } else {
        match tree.find_child(parent, LPAR) {
            Some(l) => l,
            None => return false,
        }
    };
    let mut cur = Some(lpar);
    while let Some(n) = cur.filter(|n| tree.kind(*n) != RPAR) {
        if tree.is_white_space_with_newline(n) {
            return false;
        }
        cur = tree.next_sibling(n);
    }
    true
}

fn followed_by_newline(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_next_leaf(node).is_some_and(|l| tree.is_white_space_with_newline(l))
}

fn is_preceded_by_newline(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_prev_leaf(node).is_some_and(|l| tree.is_white_space_with_newline(l))
}

fn followed_by_eol_comment(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.leaves_after(node)
        .take_while(|l| tree.is_white_space_without_newline(*l) || tree.kind(*l) == EOL_COMMENT)
        .any(|l| tree.kind(l) == EOL_COMMENT)
}

fn followed_by_function_literal_parameter_list(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL)
        && tree.next_code_sibling(node).is_some_and(|s| tree.kind(s) == VALUE_PARAMETER_LIST)
}

fn get_start_of_block(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    match tree.parent(node) {
        Some(p) if tree.kind(p) == FUNCTION_LITERAL => tree.find_child(p, LBRACE),
        _ => {
            let first = tree.first_child_leaf_or_self(node);
            if tree.kind(first) == LBRACE {
                // WHEN-entry block have LBRACE and RBRACE as first and last elements
                Some(first)
            } else {
                // Other blocks have LBRACE and RBRACE as siblings of the block
                tree.prev_code_sibling(first)
            }
        }
    }
}

fn get_end_of_block(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    match tree.parent(node) {
        Some(p) if tree.kind(p) == FUNCTION_LITERAL => tree.find_child(p, RBRACE),
        _ => {
            let last = tree.last_child_leaf_or_self(node);
            if tree.kind(last) == RBRACE {
                Some(last)
            } else {
                tree.next_code_sibling(last)
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/WrappingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::{self, LintTest};

    /// The ktlint test adds `MaxLineLengthRule`, so the max line length is the code style default
    /// (`ktlint_official`: 140) unless the test sets it.
    fn lint(id: &'static str, code: &str) -> LintTest {
        test_support::lint(id, code).max_line_length(140)
    }

    const ID: &str = "Wrapping";

    /// Given a multiline string containing a string-template as parameter value but then wrap the value to a start and end on separate lines
    #[test]
    fn given_a_multiline_string_containing_a_string_template_as_parameter_value_but_then_wrap_the() {
        let code = r#"fun foo() {
    println("${
    true
    }")
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo() {
    println(
        "${
    true
    }"
    )
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Missing newline after \"(\""),
            (4, 6, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline raw string literal then wrap and indent conditionally
    #[test]
    fn given_a_multiline_raw_string_literal_then_wrap_and_indent_conditionally() {
        let code = r#"fun foo() {
    println("""
    """)
    println("""
    """.trimIndent())
    println("""
    """.trimMargin())
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo() {
    println(
        """
    """
    )
    println(
        """
    """.trimIndent()
    )
    println(
        """
    """.trimMargin()
    )
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Missing newline after \"(\""),
            (3, 7, "Missing newline before \")\""),
            (4, 13, "Missing newline after \"(\""),
            (5, 20, "Missing newline before \")\""),
            (6, 13, "Missing newline after \"(\""),
            (7, 20, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some multiline raw string literal contain multiline string templates
    #[test]
    fn given_some_multiline_raw_string_literal_contain_multiline_string_templates() {
        let code = r#"fun foo1() {
    foo2("""${
true
    }
    text
_${
true
    }""".trimIndent(), """text""")
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo1() {
    foo2(
        """${
true
    }
    text
_${
true
    }
""".trimIndent(),
        """text"""
    )
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 10, "Missing newline after \"(\""),
            (8, 6, "Missing newline before \"\"\""),
            (8, 23, "Missing newline after \",\""),
            (8, 33, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline raw string literal as function call parameter but not starting and ending on a separate line
    #[test]
    fn given_a_multiline_raw_string_literal_as_function_call_parameter_but_not_starting_and_endin() {
        let code = r#"fun foo() {
println("""
    text

        text
""".trimIndent().toByteArray())
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo() {
println(
    """
    text

        text
""".trimIndent().toByteArray()
)
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 9, "Missing newline after \"(\""),
            (6, 30, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline raw string literal as non-first function call parameter
    #[test]
    fn given_a_multiline_raw_string_literal_as_non_first_function_call_parameter() {
        let code = r#"fun foo() {
    write(fs.getPath("/projects/.editorconfig"), """
        root = true
        [*]
        end_of_line = lf
    """.trimIndent().toByteArray())
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo() {
    write(
        fs.getPath("/projects/.editorconfig"),
        """
        root = true
        [*]
        end_of_line = lf
    """.trimIndent().toByteArray()
    )
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 11, "Missing newline after \"(\""),
            (2, 49, "Missing newline after \",\""),
            (6, 34, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some parameter lists
    #[test]
    fn given_some_parameter_lists() {
        let code = r#"class C (val a: Int, val b: Int, val e: (
r: Int
) -> Unit, val c: Int, val d: Int) {
fun f(a: Int, b: Int, e: (
r: Int
) -> Unit, c: Int, d: Int) {}
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"class C (
    val a: Int, val b: Int,
    val e: (
r: Int
) -> Unit,
    val c: Int, val d: Int
) {
fun f(
    a: Int, b: Int,
    e: (
r: Int
) -> Unit,
    c: Int, d: Int
) {}
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 10, "Missing newline after \"(\""),
            (1, 33, "Missing newline after \",\""),
            (3, 11, "Missing newline after \",\""),
            (3, 33, "Missing newline before \")\""),
            (4, 7, "Missing newline after \"(\""),
            (4, 22, "Missing newline after \",\""),
            (6, 11, "Missing newline after \",\""),
            (6, 25, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function call
    #[test]
    fn given_a_function_call() {
        let code = r#"fun main() {
    f(a, b, {
    // body
    }, c, d)

    fn(a,
       b,
       c)
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun main() {
    f(a, b, {
    // body
    }, c, d)

    fn(
        a,
       b,
       c
    )
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (6, 8, "Missing newline after \"(\""),
            (8, 8, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// testLintWhereClause
    #[test]
    fn testlintwhereclause() {
        let code = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// testLintParameterListWithComments
    #[test]
    fn testlintparameterlistwithcomments() {
        let code = r#"fun main() {
    foo(
        /*param1=*/param1,
        /*param2=*/param2
    )

    foo(
        /*param1=*/ param1,
        /*param2=*/ param2
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// test wrapping rule allows line comment
    #[test]
    fn test_wrapping_rule_allows_line_comment() {
        let code = r#"interface Foo1 {}
interface Foo2 {}
interface Foo3 {}
class Bar :
    Foo1, // this comment should be legal
    Foo2,// this comment should be legal
    Foo3 {
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// test wrapping rule allows block comment
    #[test]
    fn test_wrapping_rule_allows_block_comment() {
        let code = r#"interface Foo1 {}
interface Foo2 {}
interface Foo3 {}
class Bar :
    Foo1, /* this comment should be legal */
    Foo2,/* this comment should be legal */
    Foo3 {
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// testLintNewlineAfterEqAllowed
    #[test]
    fn testlintnewlineaftereqallowed() {
        let code = r#"private fun getImplementationVersion() =
    javaClass.`package`.implementationVersion
        ?: javaClass.getResourceAsStream("/META-INF/MANIFEST.MF")
            ?.let { stream ->
                Manifest(stream).mainAttributes.getValue("Implementation-Version")
            }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint indentation new line before return type
    #[test]
    fn lint_indentation_new_line_before_return_type() {
        let code = r#"abstract fun doPerformSomeOperation(param: ALongParameter):
    SomeLongInterface<ALongParameter.InnerClass, SomeOtherClass>
val s:
    String = ""
fun process(
    fileName:
        String
): List<Output>"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint trailing comment in multiline parameter is allowed
    #[test]
    fn lint_trailing_comment_in_multiline_parameter_is_allowed() {
        let code = r#"fun foo(param: Foo, other: String) {
    foo(
        param = param
            .copy(foo = ""), // A comment
        other = ""
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// format trailing comment in multiline parameter is allowed
    #[test]
    fn format_trailing_comment_in_multiline_parameter_is_allowed() {
        let code = r#"fun foo(param: Foo, other: String) {
    foo(
        param = param
            .copy(foo = ""), // A comment
        other = ""
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint safe-called wrapped trailing lambda is allowed
    #[test]
    fn lint_safe_called_wrapped_trailing_lambda_is_allowed() {
        let code = r#"val foo = bar
    ?.filter { number ->
        number == 0
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// format safe-called wrapped trailing lambda is allowed
    #[test]
    fn format_safe_called_wrapped_trailing_lambda_is_allowed() {
        let code = r#"val foo = bar
    ?.filter { number ->
        number == 0
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint block started with parens after if is allowed
    #[test]
    fn lint_block_started_with_parens_after_if_is_allowed() {
        let code = r#"fun test() {
    if (true)
        (1).toString()
    else
        2.toString()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// format block started with parens after if is allowed
    #[test]
    fn format_block_started_with_parens_after_if_is_allowed() {
        let code = r#"fun test() {
    if (true)
        (1).toString()
    else
        2.toString()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint if-condition with multiline call expression is indented properly
    #[test]
    fn lint_if_condition_with_multiline_call_expression_is_indented_properly() {
        let code = r#"private val gpsRegion =
    if (permissionHandler.isPermissionGranted(
            context, Manifest.permission.ACCESS_FINE_LOCATION
        )
    ) {
        // stuff
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// format if-condition with multiline call expression is indented properly
    #[test]
    fn format_if_condition_with_multiline_call_expression_is_indented_properly() {
        let code = r#"private val gpsRegion =
    if (permissionHandler.isPermissionGranted(
            context, Manifest.permission.ACCESS_FINE_LOCATION
        )
    ) {
        // stuff
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// format new line before opening quotes multiline string as parameter
    #[test]
    fn format_new_line_before_opening_quotes_multiline_string_as_parameter() {
        let code = r#"fun foo() {
    println("""
        line1
            line2
        """.trimIndent())
}"#;
        let formattedcode = r#"fun foo() {
    println(
        """
        line1
            line2
        """.trimIndent()
    )
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Missing newline after \"(\""),
            (5, 24, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// format new line before opening quotes multiline string as parameter with tab spacing
    #[test]
    fn format_new_line_before_opening_quotes_multiline_string_as_parameter_with_tab_spacing() {
        let code = r#"fun foo() {
	println("""
		line1
		    line2
		""".trimIndent())
}"#;
        let formattedcode = r#"fun foo() {
	println(
		"""
		line1
		    line2
		""".trimIndent()
	)
}"#;
        let t = lint(ID, code).rule_set_prop("indentStyle", "tab");
        t.assert_violations(&[
            (2, 10, "Missing newline after \"(\""),
            (5, 18, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// format multiline string containing quotation marks
    #[test]
    fn format_multiline_string_containing_quotation_marks() {
        let code = r#"fun foo() {
    println("""
        text ""

             text
             ""
        """.trimIndent())
}"#;
        let formattedcode = r#"fun foo() {
    println(
        """
        text ""

             text
             ""
        """.trimIndent()
    )
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Missing newline after \"(\""),
            (7, 24, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// format multiline string containing a template string as the first non blank element on the line
    #[test]
    fn format_multiline_string_containing_a_template_string_as_the_first_non_blank_element_on_the() {
        let code = r#"fun foo() {
    println("""
        ${true}

            ${true}
        """.trimIndent())
}"#;
        let formattedcode = r#"fun foo() {
    println(
        """
        ${true}

            ${true}
        """.trimIndent()
    )
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Missing newline after \"(\""),
            (6, 24, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// issue 575 - format multiline string with tabs after the margin is indented properly
    #[test]
    fn issue_575_format_multiline_string_with_tabs_after_the_margin_is_indented_properly() {
        let code = r#"val str =
    """
    	Tab at the beginning of this line but after the indentation margin
    Tab	in the middle of this string
    Tab at the end of this line.	
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint if-condition with line break and multiline call expression is indented properly
    #[test]
    fn lint_if_condition_with_line_break_and_multiline_call_expression_is_indented_properly() {
        let code = r#"// https://github.com/pinterest/ktlint/issues/871
fun function(param1: Int, param2: Int, param3: Int?): Boolean {
    return if (
        listOf(
            param1,
            param2,
            param3
        ).none { it != null }
    ) {
        true
    } else {
        false
    }
}

// https://github.com/pinterest/ktlint/issues/900
enum class Letter(val value: String) {
    A("a"),
    B("b");
}
fun broken(key: String): Letter {
    for (letter in Letter.values()) {
        if (
            letter.value
                .equals(
                    key,
                    ignoreCase = true
                )
        ) {
            return letter
        }
    }
    return Letter.B
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint property delegate is indented properly
    #[test]
    fn lint_property_delegate_is_indented_properly() {
        let code = r#"val i: Int
    by lazy { 1 }

val j = 0"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint property delegate is indented properly 2
    #[test]
    fn lint_property_delegate_is_indented_properly_2() {
        let code = r#"val i: Int
    by lazy {
        "".let {
            println(it)
        }
        1
    }

val j = 0"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint property delegate is indented properly 3
    #[test]
    fn lint_property_delegate_is_indented_properly_3() {
        let code = r#"val i: Int by lazy {
    "".let {
        println(it)
    }
    1
}

val j = 0"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint property delegate is indented properly 4
    #[test]
    fn lint_property_delegate_is_indented_properly_4() {
        let code = r#"fun lazyList() = lazy { mutableListOf<String>() }

class Test {
    val list: List<String>
        by lazyList()

    val aVar = 0
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint property delegate is indented properly 5
    #[test]
    fn lint_property_delegate_is_indented_properly_5() {
        let code = r#"fun lazyList(a: Int, b: Int) = lazy { mutableListOf<String>() }

class Test {
    val list: List<String>
        by lazyList(
            1,
            2
        )

    val aVar = 0
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint delegated properties with a lambda argument
    #[test]
    fn lint_delegated_properties_with_a_lambda_argument() {
        let code = r#"import kotlin.properties.Delegates

class Test {
    private var test
        by Delegates.vetoable("") { _, old, new ->
            true
        }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint delegation 1
    #[test]
    fn lint_delegation_1() {
        let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test1 : Foo by Bar(
    a = 1,
    b = 2,
    c = 3
)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint and format delegation 2
    #[test]
    fn lint_and_format_delegation_2() {
        let code = r#"class Test2 : Foo
by Bar(
    a = 1,
    b = 2,
    c = 3
)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint delegation 3
    #[test]
    fn lint_delegation_3() {
        let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test3 :
    Foo by Bar(
        a = 1,
        b = 2,
        c = 3
    )"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint delegation 4
    #[test]
    fn lint_delegation_4() {
        let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test4 :
    Foo
    by Bar(
        a = 1,
        b = 2,
        c = 3
    )"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint delegation 5
    #[test]
    fn lint_delegation_5() {
        let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test5 {
    companion object : Foo by Bar(
        a = 1,
        b = 2,
        c = 3
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint delegation 6
    #[test]
    fn lint_delegation_6() {
        let code = r#"data class Shortcut(val id: String, val url: String)

object Someclass : List<Shortcut> by listOf(
    Shortcut(
        id = "1",
        url = "url"
    ),
    Shortcut(
        id = "2",
        url = "asd"
    ),
    Shortcut(
        id = "3",
        url = "TV"
    )
)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint named argument
    #[test]
    fn lint_named_argument() {
        let code = r#"data class D(val a: Int, val b: Int, val c: Int)

fun test() {
    val d = D(
        a = 1,
        b =
        2,
        c = 3
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint default parameter
    #[test]
    fn lint_default_parameter() {
        let code = r#"data class D(
    val a: Int = 1,
    val b: Int =
        2,
    val c: Int = 3
)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint conditions with multi-line call expressions indented properly
    #[test]
    fn lint_conditions_with_multi_line_call_expressions_indented_properly() {
        let code = r#"fun test() {
    val result = true &&
        minOf(
            1, 2
        ) == 2
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint multiple interfaces
    #[test]
    fn lint_multiple_interfaces() {
        let code = r#"abstract class Parent(a: Int, b: Int)

interface Parent2

class Child(
    a: Int,
    b: Int
) : Parent(
    a,
    b
),
    Parent2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint newline after type reference in functions
    #[test]
    fn lint_newline_after_type_reference_in_functions() {
        let code = r#"override fun actionProcessor():
    ObservableTransformer<in SomeVeryVeryLongNameOverHereAction, out SomeVeryVeryLongNameOverHereResult> =
    ObservableTransformer { actions ->
        // ...
    }

fun generateGooooooooooooooooogle():
    Gooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooogle {
    return Gooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooogle()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint value argument list with lambda
    #[test]
    fn lint_value_argument_list_with_lambda() {
        let code = r#"fun test(i: Int, f: (Int) -> Unit) {
    f(i)
}

fun main() {
    test(1, f = {
        println(it)
    })
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint value argument list with two lambdas
    #[test]
    fn lint_value_argument_list_with_two_lambdas() {
        let code = r#"fun test(f: () -> Unit, g: () -> Unit) {
    f()
    g()
}

fun main() {
    test({
        println(1)
    }, {
        println(2)
    })
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint value argument list with anonymous function
    #[test]
    fn lint_value_argument_list_with_anonymous_function() {
        let code = r#"fun test(i: Int, f: (Int) -> Unit) {
    f(i)
}

fun main() {
    test(1, fun(it: Int) {
        println(it)
    })
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint value argument list with lambda in super type entry
    #[test]
    fn lint_value_argument_list_with_lambda_in_super_type_entry() {
        let code = r#"class A : B({
    1
}) {
    val a = 1
}

open class B(f: () -> Int)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint lambda argument and call chain
    #[test]
    fn lint_lambda_argument_and_call_chain() {
        let code = r#"class Foo {
    fun bar() {
        val foo = bar.associateBy({ item -> item.toString() }, ::someFunction).toMap()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// lint multiline expression with elvis operator in assignment
    #[test]
    fn lint_multiline_expression_with_elvis_operator_in_assignment() {
        let code = r#"fun test() {
    val a: String = ""

    val someTest: Int?

    someTest =
        a
            .toIntOrNull()
            ?: 1
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// multi line string at start of line
    #[test]
    fn multi_line_string_at_start_of_line() {
        let code = r#"fun foo() =
"""
some text
""""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multi line string but closing quotes not a separate line then wrap them to a new line
    #[test]
    fn given_a_multi_line_string_but_closing_quotes_not_a_separate_line_then_wrap_them_to_a_new_l() {
        let code = r#"fun foo() =
    """
    some text""".trimIndent()"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo() =
    """
    some text
""".trimIndent()"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[(3, 14, "Missing newline before \"\"\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1127 - Given a raw string literal followed by trimIndent in parameter list
    #[test]
    fn issue_1127_given_a_raw_string_literal_followed_by_trimindent_in_parameter_list() {
        let code = r#"interface UserRepository : JpaRepository<User, UUID> {
    @Query("""
        select u from User u
        inner join Organization o on u.organization = o
        where o = :organization
    """.trimIndent())
    fun findByOrganization(organization: Organization, pageable: Pageable): Page<User>
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"interface UserRepository : JpaRepository<User, UUID> {
    @Query(
        """
        select u from User u
        inner join Organization o on u.organization = o
        where o = :organization
    """.trimIndent()
    )
    fun findByOrganization(organization: Organization, pageable: Pageable): Page<User>
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 12, "Missing newline after \"(\""),
            (6, 20, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// format kdoc with spaces
    #[test]
    fn format_kdoc_with_spaces() {
        let code = r#"/**
 * some function1
 */
fun someFunction1() {
    return Unit
}

class SomeClass {
    /**
     * some function2
     */
    fun someFunction2() {
        return Unit
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
        let codetabs = r#"/**
 * some function1
 */
fun someFunction1() {
	return Unit
}

class SomeClass {
	/**
	 * some function2
	 */
	fun someFunction2() {
		return Unit
	}
}"#;
        let t = lint(ID, codetabs).rule_set_prop("indentStyle", "tab");
        t.assert_no_violations();
    }

    /// format kdoc with tabs
    #[test]
    fn format_kdoc_with_tabs() {
        let code = r#"/**
 * some function1
 */
fun someFunction1() {
	return Unit
}

class SomeClass {
	/**
	 * some function2
	 */
	fun someFunction2() {
		return Unit
	}
}"#;
        let t = lint(ID, code).rule_set_prop("indentStyle", "tab");
        t.assert_no_violations();
    }

    /// Issue 1210 - format supertype delegate
    #[test]
    fn issue_1210_format_supertype_delegate() {
        let code = r#"object ApplicationComponentFactory : ApplicationComponent.Factory
by DaggerApplicationComponent.factory()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1210 - format of statements after supertype delegated entry 2
    #[test]
    fn issue_1210_format_of_statements_after_supertype_delegated_entry_2() {
        let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test4 :
    Foo
    by Bar(
        a = 1,
        b = 2,
        c = 3
    )

// The next line ensures that the fix regarding the expectedIndex due to alignment of "by" keyword in
// class above, is still in place. Without this fix, the expectedIndex would hold a negative value,
// resulting in the formatting to crash on the next line.
val bar = 1"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1330 - Function with lambda parameter having a default value is allowed on a single line
    #[test]
    fn issue_1330_function_with_lambda_parameter_having_a_default_value_is_allowed_on_a_single_li() {
        let code = r#"fun func(lambdaArg: Unit.() -> Unit = {}, secondArg: Int) {
    println()
}
fun func(lambdaArg: Unit.(a: String) -> Unit = { it -> it.toUpperCaseAsciiOnly() }, secondArg: Int) {
    println()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Function with multiple lambda parameters can be formatted differently
    #[test]
    fn function_with_multiple_lambda_parameters_can_be_formatted_differently() {
        let code = r#"// https://github.com/pinterest/ktlint/issues/764#issuecomment-646822853
val foo1 = println({
    bar()
}, {
    bar()
})
// Other formats which should be allowed as well
val foo2 = println(
    {
        bar()
    },
    { bar() }
)
val foo3 = println(
    // Some comment
    {
        bar()
    },
    // Some comment
    { bar() }
)
val foo4 = println(
    /* Some comment */
    {
        bar()
    },
    /* Some comment */
    { bar() }
)
val foo5 = println(
    { bar() },
    { bar() }
)
val foo6 = println(
    // Some comment
    { bar() },
    // Some comment
    { bar() }
)
val foo7 = println(
    /* Some comment */
    { bar() },
    /* Some comment */
    { bar() }
)
val foo8 = println(
    { bar() }, { bar() }
)
val foo9 = println({ bar() }, { bar()})"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class with one supertype with a multiline call entry then do not reformat
    #[test]
    fn given_a_class_with_one_supertype_with_a_multiline_call_entry_then_do_not_reformat() {
        let code = r#"class FooBar : Foo({
})"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class for which all supertypes start on the same line but the last supertype has a multiline call entry then do not reformat
    #[test]
    fn given_a_class_for_which_all_supertypes_start_on_the_same_line_but_the_last_supertype_has_a() {
        let code = r#"class FooBar : Foo1, Foo2({
})"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class with supertypes start on different lines then place each supertype on a separate line
    #[test]
    fn given_a_class_with_supertypes_start_on_different_lines_then_place_each_supertype_on_a_sepa() {
        let code = r#"class FooBar : Foo1, Foo2,
    Bar1, Bar2"#;
        // Fixes are computed on the unmodified tree (ktlint applies them one after another on the mutated tree).
        let formattedcode = r#"class FooBar :
    Foo1,
Foo2,
    Bar1,
Bar2"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 15, "Missing newline after \":\""),
            (1, 21, "Missing newline after \",\""),
            (2, 10, "Missing newline after \",\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class for which the supertypes start on a next line then do not reformat
    #[test]
    fn given_a_class_for_which_the_supertypes_start_on_a_next_line_then_do_not_reformat() {
        let code = r#"class FooBar :
    Foo1, Foo2({
})"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class for which the supertypes start on a next line but they not all start on the same line then place each supertype on a separate line
    #[test]
    fn given_a_class_for_which_the_supertypes_start_on_a_next_line_but_they_not_all_start_on_the() {
        let code = r#"class FooBar :
    Foo1, Foo2,
    Bar1, Bar2"#;
        let formattedcode = r#"class FooBar :
    Foo1,
    Foo2,
    Bar1,
    Bar2"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 10, "Missing newline after \",\""),
            (3, 10, "Missing newline after \",\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a when condition with a multiline expression without block after the arrow then start that expression on the next line
    #[test]
    fn given_a_when_condition_with_a_multiline_expression_without_block_after_the_arrow_then_star() {
        let code = r#"val bar = when (foo) {
    1 -> true
    2 ->
        false
    3 -> false ||
        true
    4 -> false || foobar({
    }) // Special case which is allowed
    else -> {
        true
    }
}"#;
        let formattedcode = r#"val bar = when (foo) {
    1 -> true
    2 ->
        false
    3 ->
        false ||
        true
    4 -> false || foobar({
    }) // Special case which is allowed
    else -> {
        true
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 8, "Missing newline after \"->\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an multiline argument list which is incorrectly formatted then reformat 
    #[test]
    fn given_an_multiline_argument_list_which_is_incorrectly_formatted_then_reformat() {
        let code = r#"fun foo() =
    bar(a,
        b,
        c)"#;
        let formattedcode = r#"fun foo() =
    bar(
        a,
        b,
        c
    )"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 9, "Missing newline after \"(\""),
            (4, 9, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function call and last parameter value is a function call then the closing parenthesis may be on a single line
    #[test]
    fn given_a_function_call_and_last_parameter_value_is_a_function_call_then_the_closing_parenth() {
        let code = r#"val foobar = foo(""
    + ""
    + bar("" // IDEA quirk (ignored)
    ))"#;
        let formattedcode = r#"val foobar = foo(
    ""
    + ""
    + bar(
        "" // IDEA quirk (ignored)
    )
)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Missing newline after \"(\""),
            (3, 11, "Missing newline after \"(\""),
            (4, 5, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Multiline string starting at position 0
    #[test]
    fn multiline_string_starting_at_position_0() {
        let code = r#"fun foo() {
    println("""
    text

        text
_""".trimIndent())
}"#;
        // Output of this rule alone; ktlint's expectation also includes the fixes of the additional IndentationRule.
        let formattedcode = r#"fun foo() {
    println(
        """
    text

        text
_
""".trimIndent()
    )
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Missing newline after \"(\""),
            (6, 2, "Missing newline before \"\"\""),
            (6, 17, "Missing newline before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1375 - Do not wrap raw string literal when not followed by trimIndent or trimMargin
    #[test]
    fn issue_1375_do_not_wrap_raw_string_literal_when_not_followed_by_trimindent_or_trimmargin() {
        let code = r#"val someCodeBlock = """
  foo()""""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1375 - Wrap raw string literal when followed by trimIndent
    #[test]
    fn issue_1375_wrap_raw_string_literal_when_followed_by_trimindent() {
        let code = r#"val someCodeBlock = """
  foo()""".trimIndent()"#;
        let formattedcode = r#"val someCodeBlock = """
  foo()
""".trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 8, "Missing newline before \"\"\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1375 - Wrap raw string literal when followed by trimMargin
    #[test]
    fn issue_1375_wrap_raw_string_literal_when_followed_by_trimmargin() {
        let code = r#"val someCodeBlock = """
  foo()""".trimMargin()"#;
        let formattedcode = r#"val someCodeBlock = """
  foo()
""".trimMargin()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 8, "Missing newline before \"\"\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1350 - Given a for-statement with a newline in the expression only then do not wrap
    #[test]
    fn issue_1350_given_a_for_statement_with_a_newline_in_the_expression_only_then_do_not_wrap() {
        let code = r#"fun foo() {
    for (item in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1578 - Given a destructuring declaration followed by a trailing comma then do not require it to be followed by a newline as no other value parameter follows
    #[test]
    fn issue_1578_given_a_destructuring_declaration_followed_by_a_trailing_comma_then_do_not_requ() {
        let code = r#"// fun foo(block: (Pair<Int, Int>) -> Unit) {}
val bar =
    foo {
            (
                a,
                b,
            ),
        ->
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a block starting and ending on the same line > A single line block on a line which does not exceed the max line length is not wrapped
    #[test]
    fn given_a_block_starting_and_ending_on_the_same_line_a_single_line_block_on_a_line_which_doe() {
        let code = r#"// Max line length marker:                                                   #
class Bar {
    val bar by lazy { foo("foooooooooooooooooooooooooooooooooooooooo", true) }
}"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Given a block starting and ending on the same line > Issue 1643 - Wrap a block in case line including the block is violating the max line length
    #[test]
    fn given_a_block_starting_and_ending_on_the_same_line_issue_1643_wrap_a_block_in_case_line_in() {
        let code = r#"// Max line length marker:                                                   #
class Bar {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy { fooooooooooooo("fooooooooooooooooooooooooooooooooooooooooooooo", true) }
}"#;
        // Fixes are computed on the unmodified tree (ktlint applies them one after another on the mutated tree).
        let formattedcode = r#"// Max line length marker:                                                   #
class Bar {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        fooooooooooooo("fooooooooooooooooooooooooooooooooooooooooooooo", true) }
}"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_violations(&[(3, 52, "Missing newline after \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a block starting and ending on the same line > Wrap a multiline block not containing a newline between the LBRACE and the first statement in that block even in case the line containing the start of the block does not exceed the max-line-length
    #[test]
    fn given_a_block_starting_and_ending_on_the_same_line_wrap_a_multiline_block_not_containing_a() {
        let code = r#"class Bar {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy { "foo"
    }
}"#;
        let formattedcode = r#"class Bar {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        "foo"
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 52, "Missing newline after \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a block starting and ending on the same line > Wrap a multiline block not containing a newline between the last statement in the block and the RBRACE even in case the line containing the end of the block does not exceed the max-line-length
    #[test]
    fn given_a_block_starting_and_ending_on_the_same_line_wrap_a_multiline_block_not_containing_a_2() {
        let code = r#"class Bar {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        "foo" }
}"#;
        let formattedcode = r#"class Bar {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        "foo"
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 14, "Missing newline before \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a block starting and ending on the same line > Wrap a multiline block not containing whitespace elements before or after the block
    #[test]
    fn given_a_block_starting_and_ending_on_the_same_line_wrap_a_multiline_block_not_containing_w() {
        let code = r#"class Bar {
    val bar by lazy {"""foo
            foo"""}
}"#;
        let formattedcode = r#"class Bar {
    val bar by lazy {
        """foo
            foo"""
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 22, "Missing newline after \"{\""),
            (3, 18, "Missing newline before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a block with an EOL comment on the same line as the opening brace then the EOL comment should not be wrapped
    #[test]
    fn given_a_block_with_an_eol_comment_on_the_same_line_as_the_opening_brace_then_the_eol_comme() {
        let code = r#"val foo = fooBar { // some EOL comment
    bar()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1776 - Given a string template containing a block > Given that the string template is on a separate line in the raw string literal
    #[test]
    fn issue_1776_given_a_string_template_containing_a_block_given_that_the_string_template_is_on() {
        let code = r#"// Max line length marker:                        #
fun getQueryString(query: QueryRequest): String {
    val q = """
        SELECT *
        FROM table
        WHERE 1 = 1
        ${query.gameId?.let { "AND id = ?" } ?: ""}
    """
    return q
}"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 1776 - Given a string template containing a block > Given that the string template is preceded by some text on the same line in the raw string literal
    #[test]
    fn issue_1776_given_a_string_template_containing_a_block_given_that_the_string_template_is_pr() {
        let code = r#"// Max line length marker:                               #
fun getQueryString(query: QueryRequest): String {
    val q = """
        SELECT *
        FROM table
        WHERE ${query.gameId?.let { "id = ?" } ?: "1 = 1"}
    """
    return q
}"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 1776 - Given a string template containing a block > Given that the string template is followed by some text on the same line in the raw string literal
    #[test]
    fn issue_1776_given_a_string_template_containing_a_block_given_that_the_string_template_is_fo() {
        let code = r#"// Max line length marker:                                            #
fun getQueryString(query: QueryRequest): String {
    val q = """
        SELECT *
        FROM table
        WHERE ${query.gameId?.let { "id = ?" } ?: "1 = 1"} OR level = ?
    """
    return q
}"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Given a multiline type argument list > Given a single line type argument list then do not report a violation
    #[test]
    fn given_a_multiline_type_argument_list_given_a_single_line_type_argument_list_then_do_not_re() {
        let code = r#"val fooBar: FooBar<String, String> = emptyList()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline type argument list > Given that newline is missing before some type projections
    #[test]
    fn given_a_multiline_type_argument_list_given_that_newline_is_missing_before_some_type_projec() {
        let code = r#"val fooBar: FooBar<Foo1, Foo2,
    Bar1, Bar2,
    > = emptyList()"#;
        let formattedcode = r#"val fooBar: FooBar<
    Foo1,
    Foo2,
    Bar1,
    Bar2,
    > = emptyList()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 20, "A newline was expected before 'Foo1'"),
            (1, 26, "A newline was expected before 'Foo2'"),
            (2, 11, "A newline was expected before 'Bar2'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline type argument list > Given that newline is missing before the closing angle bracket
    #[test]
    fn given_a_multiline_type_argument_list_given_that_newline_is_missing_before_the_closing_angl() {
        let code = r#"val fooBar: List<
    Bar> = emptyList()"#;
        let formattedcode = r#"val fooBar: List<
    Bar
    > = emptyList()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 8, "A newline was expected before '>'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline type argument list > Issue 1808 - Given a line including a block with exact length of line maximum
    #[test]
    fn given_a_multiline_type_argument_list_issue_1808_given_a_line_including_a_block_with_exact() {
        let code = r#"// Max line length marker:               #
val foo = "fooooooooooooooo".map { "bar" }

// Keep blank line above"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 1867 - Given a multiline type parameter list then wrap each type parameter to a new line
    #[test]
    fn issue_1867_given_a_multiline_type_parameter_list_then_wrap_each_type_parameter_to_a_new_li() {
        let code = r#"fun <
    Foo, Bar,
    FooBar,
    > foobar()"#;
        let formattedcode = r#"fun <
    Foo,
    Bar,
    FooBar,
    > foobar()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 10, "A newline was expected before 'Bar'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda expression containing a function literal
    #[test]
    fn given_a_lambda_expression_containing_a_function_literal() {
        let code = r#"val foo = {
    Foo { "foo" }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// if else with comments after curly braces
    #[test]
    fn if_else_with_comments_after_curly_braces() {
        let code = r#"val foo =
    if (true) { // comment 1
        "foo"
    } else { // comment 2
        "bar"
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a nested function literal
    #[test]
    fn given_a_nested_function_literal() {
        let code = r#"val foo =
    bar {
        { Foobar() }
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }


}
