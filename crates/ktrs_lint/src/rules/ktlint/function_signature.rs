//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionSignatureRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper configuration (`forceMultilineWhenParameterCountGreaterOrEqualThan`, `functionBodyExpressionWrapping`,
//! `maxLineLength`, `indentSize`) from detekt-rules-ktlint-wrapper FunctionSignature.kt (detekt contributors;
//! Apache License 2.0).
//!
//! Translation notes:
//! - ktlint collects the leaves of the function (`collectLeavesRecursively`) and slices them with `childrenBetween`. The
//!   leaves of a node are contiguous in the flat preorder tree, so a slice is represented by its first and last leaf and
//!   its joined text is the source text between them.
//! - Linting never mutates the tree, so all lengths (including `recalculateRemainingLengthForFirstLineOfBodyExpression`)
//!   are computed on the original code, like ktlint does in lint mode.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{
    code_style, emit_with_fix, max_line_length, remove, replace, upsert_whitespace_after, upsert_whitespace_before,
    CodeStyle, IndentConfig, MAX_LINE_LENGTH_OFF, RULE_SET,
};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionSignature",
            rule_set: RULE_SET,
            description: "Format signature to be single when possible, multiple lines otherwise.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionSignature {
                meta: meta.clone(),
                code_style: code_style(config),
                indent_config: IndentConfig::from_config(config),
                max_line_length: max_line_length(config),
                minimum_parameters: parse_force_multiline_threshold(
                    &config.str_or("forceMultilineWhenParameterCountGreaterOrEqualThan", "2147483647"),
                ),
                body_wrapping: BodyExpressionWrapping::parse(
                    &config.str_or("functionBodyExpressionWrapping", "default"),
                ),
            })
        },
    }
}

/// Parsing of a `..._force_multiline_when_parameter_count_greater_or_equal_than` property value as passed by the wrapper:
/// `unset` and invalid (non-positive or non-numeric) values mean "never force" (`Int.MAX_VALUE`, the property's generic
/// default).
pub(super) fn parse_force_multiline_threshold(value: &str) -> usize {
    match value.trim().to_ascii_lowercase().parse::<i64>() {
        Ok(n) if n > 0 && n <= i32::MAX as i64 => n as usize,
        _ => i32::MAX as usize,
    }
}

/// `FunctionSignatureRule.FunctionBodyExpressionWrapping`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyExpressionWrapping {
    Default,
    Multiline,
    Always,
}

impl BodyExpressionWrapping {
    /// `EnumValueParser` on the lower-cased value; invalid values fall back to the generic default `default`.
    fn parse(s: &str) -> BodyExpressionWrapping {
        match s.trim().to_ascii_lowercase().as_str() {
            "multiline" => BodyExpressionWrapping::Multiline,
            "always" => BodyExpressionWrapping::Always,
            _ => BodyExpressionWrapping::Default,
        }
    }
}

struct FunctionSignature {
    meta: RuleMeta,
    code_style: CodeStyle,
    indent_config: IndentConfig,
    max_line_length: usize,
    minimum_parameters: usize,
    body_wrapping: BodyExpressionWrapping,
}

impl Rule for FunctionSignature {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &fun in ctx.nodes(FUN) {
            // ktlint requires a value parameter list (`requireNotNull`); functions without one only occur in broken code.
            let Some(vpl) = tree.find_child(fun, VALUE_PARAMETER_LIST) else { continue };
            let sig = signature(tree, fun);
            // Rewriting function signatures containing comments is not attempted.
            if sig.is_some_and(|s| s.leaves(tree).any(|l| matches!(tree.kind(l), EOL_COMMENT | BLOCK_COMMENT))) {
                continue;
            }
            Visit { rule: self, tree, fun, vpl, sig }.visit_function_signature(ctx);
        }
    }
}

/// A contiguous run of leaves (`first..=last` in preorder).
#[derive(Clone, Copy)]
struct LeafRange {
    first: NodeId,
    last: NodeId,
}

impl LeafRange {
    fn leaves<'t>(&self, tree: &'t SyntaxTree) -> impl Iterator<Item = NodeId> + 't {
        (self.first.0..=self.last.0).map(NodeId).filter(move |n| tree.is_leaf(*n))
    }

    fn text<'t>(&self, tree: &'t SyntaxTree) -> &'t str {
        &tree.text()[tree.start(self.first) as usize..tree.end(self.last) as usize]
    }
}

/// `childrenBetween` over the leaves of `node`: from the leaf `start` up to and including the first leaf matching `end`
/// (or the last leaf of `node`). `None` when `start` is not a leaf of `node`.
fn leaves_between(tree: &SyntaxTree, node: NodeId, start: NodeId, end: impl Fn(NodeId) -> bool) -> Option<LeafRange> {
    let subtree_end = tree.node(node).subtree_end;
    if !(start.0 > node.0 && start.0 < subtree_end && tree.is_leaf(start)) {
        return None;
    }
    let mut last = start;
    for i in start.0 + 1..subtree_end {
        let n = NodeId(i);
        if tree.is_leaf(n) {
            last = n;
            if end(n) {
                break;
            }
        }
    }
    Some(LeafRange { first: start, last })
}

/// `functionSignatureNodes`: from the first code leaf of the signature up to and including the `{` of the body block or
/// the `=` of the body expression.
fn signature(tree: &SyntaxTree, fun: NodeId) -> Option<LeafRange> {
    let first = tree.first_leaf(first_code_child(tree, fun)?);
    let start_of_body_block = tree.find_child(fun, BLOCK).and_then(|b| tree.first_child(b));
    let start_of_body_expression = tree.find_child(fun, EQ);
    leaves_between(tree, fun, first, |n| Some(n) == start_of_body_block || Some(n) == start_of_body_expression)
}

/// `getFirstCodeChild`.
fn first_code_child(tree: &SyntaxTree, fun: NodeId) -> Option<NodeId> {
    let Some(modifier_list) = tree.find_child(fun, MODIFIER_LIST) else {
        return tree.kt_next_code_leaf(fun);
    };
    for c in tree.children(modifier_list) {
        match tree.kind(c) {
            // `CONTEXT_RECEIVER_LIST` is an alias of `CONTEXT_PARAMETER_LIST` in the Kotlin PSI.
            CONTEXT_PARAMETER_LIST => {
                let after = tree.kt_next_leaf(tree.last_leaf(c));
                // Ignore a context receiver (and the newline) when followed by a newline.
                return if after.is_some_and(|a| tree.is_white_space_with_newline(a)) {
                    after.and_then(|a| tree.kt_next_leaf(a))
                } else {
                    Some(c)
                };
            }
            ANNOTATION | ANNOTATION_ENTRY | WHITE_SPACE => {}
            _ => return Some(c),
        }
    }
    tree.next_code_sibling(modifier_list)
}

/// `isWhiteSpaceWithoutNewlineOrNull`.
fn is_white_space_without_newline_or_null(tree: &SyntaxTree, n: Option<NodeId>) -> bool {
    n.is_none_or(|n| tree.is_white_space_without_newline(n))
}

/// `INDENT_WITH_CLOSING_PARENTHESIS` (`\s*\) =`, whole match).
fn is_indent_with_closing_parenthesis(line: &str) -> bool {
    line.trim_start_matches([' ', '\t', '\n', '\u{0B}', '\u{0C}', '\r']) == ") ="
}

struct Visit<'r, 't> {
    rule: &'r FunctionSignature,
    tree: &'t SyntaxTree,
    fun: NodeId,
    vpl: NodeId,
    sig: Option<LeafRange>,
}

impl<'t> Visit<'_, 't> {
    fn sig_text(&self) -> &'t str {
        self.sig.map_or("", |s| s.text(self.tree))
    }

    fn len(&self, n: Option<NodeId>) -> i64 {
        n.map_or(0, |n| utf16_len(self.tree.node_text(n)) as i64)
    }

    fn parameters(&self) -> impl Iterator<Item = NodeId> + 't {
        let tree = self.tree;
        tree.children(self.vpl).filter(move |c| tree.kind(*c) == VALUE_PARAMETER)
    }

    fn visit_function_signature(&self, ctx: &mut FileContext<'_>) {
        let tree = self.tree;
        let rule = self.rule;
        let parameter_count = self.parameters().count();
        let force_multiline_signature = parameter_count >= rule.minimum_parameters
            || self.parameters().any(|p| tree.text_contains(p, '\n'))
            || (rule.code_style == CodeStyle::KtlintOfficial && self.parameters().any(|p| is_annotated(tree, p)));
        let has_eq = tree.find_child(self.fun, EQ).is_some();
        if rule.max_line_length != MAX_LINE_LENGTH_OFF {
            let max_line_length = rule.max_line_length as i64;
            let single_line_length = self.single_line_signature_length(ctx);
            // Function signatures without parameters are never rewritten (left to the max-line-length rule).
            let rewrite_with_parameters = parameter_count > 0 && single_line_length > max_line_length;
            if force_multiline_signature || rewrite_with_parameters {
                self.fix_value_parameter_list(ctx, true, false);
                if !has_eq {
                    self.fix_whitespace_before_body_block(ctx, false);
                } else {
                    let length_of_last_line = self.remaining_length_for_first_line_of_body_expression();
                    self.fix_function_body_expression(ctx, max_line_length - length_of_last_line);
                }
            } else {
                self.fix_value_parameter_list(ctx, false, false);
                if !has_eq {
                    self.fix_whitespace_before_body_block(ctx, false);
                } else {
                    self.fix_function_body_expression(ctx, max_line_length - single_line_length);
                }
            }
        } else {
            // Without max line length, keep a single line signature only when it already is single line.
            let single_line = !self.sig_text().contains('\n');
            self.fix_value_parameter_list(ctx, force_multiline_signature || !single_line, false);
            self.fix_function_body_expression(ctx, MAX_LINE_LENGTH_OFF as i64);
        }
    }

    /// `recalculateRemainingLengthForFirstLineOfBodyExpression`: indent + the signature from the closing parenthesis.
    fn remaining_length_for_first_line_of_body_expression(&self) -> i64 {
        let tree = self.tree;
        let indent = utf16_len(tree.kt_indent_without_newline(self.fun)) as i64;
        let tail = match (tree.find_child(self.vpl, RPAR), self.sig) {
            (Some(rpar), Some(sig)) if rpar.0 >= sig.first.0 && rpar.0 <= sig.last.0 => {
                utf16_len(&tree.text()[tree.start(rpar) as usize..tree.end(sig.last) as usize]) as i64
            }
            _ => 0,
        };
        indent + tail
    }

    /// `calculateFunctionSignatureLengthAsSingleLineSignature`.
    fn single_line_signature_length(&self, ctx: &mut FileContext<'_>) -> i64 {
        let tree = self.tree;
        let actual = utf16_len(tree.kt_indent_without_newline(self.fun)) as i64 + utf16_len(self.sig_text()) as i64;
        let block_correction =
            if tree.find_child(self.fun, EQ).is_none() { self.fix_whitespace_before_body_block(ctx, true) } else { 0 };
        actual + self.fix_value_parameter_list(ctx, false, true) + block_correction
    }

    /// `fixWhiteSpacesInValueParameterList`; returns the whitespace correction in dry-run mode.
    fn fix_value_parameter_list(&self, ctx: &mut FileContext<'_>, multiline: bool, dry_run: bool) -> i64 {
        match self.parameters().next() {
            None => self.fix_empty_value_parameter_list(ctx, dry_run),
            Some(first) => {
                self.fix_before_first_parameter(ctx, first, multiline, dry_run)
                    + self.fix_between_parameters(ctx, first, multiline, dry_run)
                    + self.fix_before_closing_parenthesis(ctx, multiline, dry_run)
            }
        }
    }

    fn fix_empty_value_parameter_list(&self, ctx: &mut FileContext<'_>, dry_run: bool) -> i64 {
        let tree = self.tree;
        let mut elements = tree.children(self.vpl).filter(|c| !matches!(tree.kind(*c), LPAR | RPAR));
        let Some(ws) = elements.next() else { return 0 };
        // ktlint requires at most one element here (comments were excluded before); it fails otherwise.
        if elements.next().is_some() {
            return 0;
        }
        if dry_run {
            return -self.len(Some(ws));
        }
        emit_with_fix(ctx, self.fun, tree.start(ws), "No whitespace expected in empty parameter list", || {
            vec![remove(tree, ws)]
        });
        0
    }

    fn fix_before_first_parameter(
        &self,
        ctx: &mut FileContext<'_>,
        first: NodeId,
        multiline: bool,
        dry_run: bool,
    ) -> i64 {
        let tree = self.tree;
        let Some(first_child) = tree.first_child(first) else { return 0 };
        let ws = tree.kt_prev_leaf(first_child).filter(|l| tree.is_white_space(*l));
        if multiline {
            let expected = self.rule.indent_config.child_indent_of(tree, self.fun);
            if ws.is_none_or(|ws| tree.node_text(ws) != expected) {
                if dry_run {
                    return utf16_len(&expected) as i64 - self.len(ws);
                }
                let lpar = tree.first_child(self.vpl);
                emit_with_fix(ctx, self.fun, tree.start(first), "Newline expected after opening parenthesis", || {
                    lpar.map(|l| upsert_whitespace_after(tree, l, expected)).into_iter().collect()
                });
            }
        } else if let Some(ws) = ws {
            if dry_run {
                return -self.len(Some(ws));
            }
            emit_with_fix(
                ctx,
                self.fun,
                tree.start(first_child),
                "No whitespace expected between opening parenthesis and first parameter name",
                || vec![remove(tree, ws)],
            );
        }
        0
    }

    fn fix_between_parameters(&self, ctx: &mut FileContext<'_>, first: NodeId, multiline: bool, dry_run: bool) -> i64 {
        let tree = self.tree;
        let mut correction = 0;
        for parameter in self.parameters().filter(|p| *p != first) {
            let Some(first_child) = tree.first_child(parameter) else { continue };
            let ws = tree.kt_prev_leaf(first_child).filter(|l| tree.is_white_space(*l));
            if multiline {
                let expected = self.rule.indent_config.child_indent_of(tree, self.fun);
                if ws.is_none_or(|ws| tree.node_text(ws) != expected) {
                    if dry_run {
                        correction += utf16_len(&expected) as i64 - self.len(ws);
                    } else {
                        emit_with_fix(
                            ctx,
                            self.fun,
                            tree.start(parameter),
                            "Parameter should start on a newline",
                            || vec![upsert_whitespace_before(tree, first_child, expected)],
                        );
                    }
                }
            } else if ws.is_none_or(|ws| tree.node_text(ws) != " ") {
                if dry_run {
                    correction += 1 - self.len(ws);
                } else {
                    emit_with_fix(
                        ctx,
                        self.fun,
                        tree.start(first_child),
                        "Single whitespace expected before parameter",
                        || vec![upsert_whitespace_before(tree, first_child, " ")],
                    );
                }
            }
        }
        correction
    }

    fn fix_before_closing_parenthesis(&self, ctx: &mut FileContext<'_>, multiline: bool, dry_run: bool) -> i64 {
        let tree = self.tree;
        let newline_and_indent = tree.kt_indent(self.fun);
        let Some(rpar) = tree.find_child(self.vpl, RPAR) else {
            // `closingParenthesis!!` would fail in ktlint when a newline is expected.
            return 0;
        };
        let ws = tree.prev_sibling(rpar).filter(|p| tree.is_white_space(*p));
        if multiline {
            if ws.is_none_or(|ws| tree.node_text(ws) != newline_and_indent) {
                if dry_run {
                    return utf16_len(&newline_and_indent) as i64 - self.len(ws);
                }
                emit_with_fix(ctx, self.fun, tree.start(rpar), "Newline expected before closing parenthesis", || {
                    vec![upsert_whitespace_before(tree, rpar, newline_and_indent)]
                });
            }
        } else if let Some(ws) = ws.filter(|ws| tree.kt_next_leaf(*ws).is_some_and(|n| tree.kind(n) == RPAR)) {
            if dry_run {
                return -self.len(Some(ws));
            }
            emit_with_fix(
                ctx,
                self.fun,
                tree.start(ws),
                "No whitespace expected between last parameter and closing parenthesis",
                || vec![remove(tree, ws)],
            );
        }
        0
    }

    /// `fixWhitespaceBeforeFunctionBodyBlock`.
    fn fix_whitespace_before_body_block(&self, ctx: &mut FileContext<'_>, dry_run: bool) -> i64 {
        let tree = self.tree;
        let Some(block) = tree.find_child(self.fun, BLOCK).filter(|b| tree.find_child(*b, LBRACE).is_some()) else {
            return 0;
        };
        let ws = tree.kt_prev_leaf(block).filter(|l| tree.is_white_space(*l));
        if ws.is_none_or(|ws| tree.node_text(ws) != " ") {
            if dry_run {
                return 1 - self.len(ws);
            }
            emit_with_fix(ctx, self.fun, tree.start(block), "Expected a single space before body block", || {
                vec![upsert_whitespace_before(tree, block, " ")]
            });
        }
        0
    }

    /// `fixFunctionBodyExpression`.
    fn fix_function_body_expression(&self, ctx: &mut FileContext<'_>, max_length_remaining: i64) {
        let tree = self.tree;
        let rule = self.rule;
        let Some(last_node_of_signature) = tree.find_child(self.fun, EQ).and_then(|eq| tree.kt_next_leaf(eq)) else {
            return;
        };
        // `getFunctionBody`: the leaves of the function from `last_node_of_signature` on.
        let Some(body) = leaves_between(tree, self.fun, last_node_of_signature, |_| false) else { return };
        let ws_before = Some(body.first).filter(|f| tree.is_white_space(*f));
        // `dropWhile { it.isWhiteSpace20 }`
        let Some(expression_first) = body.leaves(tree).find(|l| !tree.is_white_space(*l)) else { return };
        let expression = LeafRange { first: expression_first, last: body.last };
        let expression_text = expression.text(tree);
        let first_line = expression_text.split('\n').next().unwrap_or("");
        let first_line_length = utf16_len(first_line) as i64;
        let single_line_expression = !expression_text.contains('\n');
        let wrapping = rule.body_wrapping;

        if let Some(ws) = ws_before.filter(|ws| tree.is_white_space_with_newline(*ws)) {
            // Never merge an annotated expression body with the function signature (conflicts with the annotation rule).
            if tree.next_code_sibling(last_node_of_signature).is_some_and(|s| tree.kind(s) == ANNOTATED_EXPRESSION) {
                return;
            }
            let merge = if wrapping == BodyExpressionWrapping::Always {
                false
            } else if first_line_length < max_length_remaining {
                (wrapping == BodyExpressionWrapping::Default && !is_multiline_string_template(tree, expression))
                    || (wrapping == BodyExpressionWrapping::Multiline && single_line_expression)
                    || self.is_multiline_signature_without_explicit_return_type()
            } else {
                false
            };
            if merge {
                emit_with_fix(
                    ctx,
                    self.fun,
                    tree.start(ws),
                    "First line of body expression fits on same line as function signature",
                    || vec![replace(tree, ws, " ")],
                );
            }
        } else if is_white_space_without_newline_or_null(tree, ws_before) {
            if self.is_multiline_signature_without_explicit_return_type()
                && first_line_length + 1 <= max_length_remaining
                && wrapping != BodyExpressionWrapping::Always
            {
                if ws_before.is_none_or(|ws| tree.node_text(ws) != " ") {
                    emit_with_fix(
                        ctx,
                        self.fun,
                        tree.start(expression_first),
                        "Single whitespace expected before expression body",
                        || vec![upsert_whitespace_before(tree, expression_first, " ")],
                    );
                }
            } else if first_line_length + 1 > max_length_remaining
                || (wrapping == BodyExpressionWrapping::Multiline && !single_line_expression)
                || wrapping == BodyExpressionWrapping::Always
            {
                let indent = rule.indent_config.child_indent_of(tree, self.fun);
                emit_with_fix(
                    ctx,
                    self.fun,
                    tree.start(expression_first),
                    "Newline expected before expression body",
                    || vec![upsert_whitespace_before(tree, expression_first, indent)],
                );
            }
        }
    }

    /// `isMultilineFunctionSignatureWithoutExplicitReturnType`: the last line of the signature is `) =` (the end node
    /// passed by ktlint lies after the signature, so the whole signature is used).
    fn is_multiline_signature_without_explicit_return_type(&self) -> bool {
        self.sig.is_some_and(|_| is_indent_with_closing_parenthesis(self.sig_text().rsplit('\n').next().unwrap_or("")))
    }
}

/// `isMultilineStringTemplate`: the expression starts with a raw string whose content starts with a newline.
fn is_multiline_string_template(tree: &SyntaxTree, expression: LeafRange) -> bool {
    expression.leaves(tree).find(|l| tree.is_code(*l)).is_some_and(|first| {
        tree.kind(first) == OPEN_QUOTE && tree.kt_next_leaf(first).is_some_and(|n| tree.node_text(n).starts_with('\n'))
    })
}

/// `isAnnotated`: the parameter's modifier list contains an annotation entry.
fn is_annotated(tree: &SyntaxTree, parameter: NodeId) -> bool {
    tree.find_child(parameter, MODIFIER_LIST)
        .is_some_and(|ml| tree.children(ml).any(|c| tree.kind(c) == ANNOTATION_ENTRY))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionSignatureRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::{lint, LintTest};

    /// ktlint's test setup for this rule: `MaxLineLengthRule` is added, so max line length is the code style default, and
    /// the rule's properties take their code style dependent ktlint defaults (the detekt wrapper always passes its own
    /// defaults instead, see the wrapper tests at the end).
    fn fs_style(code: &str, code_style: &str) -> LintTest {
        let (max_line_length, force_multiline, body_wrapping) = match code_style {
            "ktlint_official" => (140, "2", "multiline"),
            "android_studio" => (100, "unset", "default"),
            _ => (i32::MAX as usize, "unset", "default"),
        };
        lint(ID, code)
            .code_style(code_style)
            .max_line_length(max_line_length)
            .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", force_multiline)
            .prop("functionBodyExpressionWrapping", body_wrapping)
    }

    fn fs(code: &str) -> LintTest {
        fs_style(code, "ktlint_official")
    }

    const ID: &str = "FunctionSignature";

    /// Given a single line function signature which is smaller than or equal to the max line length, and the function is followed by a body block, then do no change the signature
    #[test]
    fn given_a_single_line_function_signature_which_is_smaller_than_or_equal_to_the_max_line_leng() {
        let code = r#"// Max line length marker:            #
fun f(a: Any, b: Any, c: Any): String {
    // body
}"#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_no_violations();
    }

    /// Given a single line function signature which is equal to the max line length but missing a space before the opening brace of the body block, and the function is followed by a body block, then do no change the signature
    #[test]
    fn given_a_single_line_function_signature_which_is_equal_to_the_max_line_length_but_missing_a() {
        let code = r#"// Max line length marker:           #
fun f(a: Any, b: Any, c: Any): String{
    // body
}"#;
        let formattedcode = r#"// Max line length marker:           #
fun f(
    a: Any,
    b: Any,
    c: Any
): String {
    // body
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[
            (2, 7, "Newline expected after opening parenthesis"),
            (2, 15, "Parameter should start on a newline"),
            (2, 23, "Parameter should start on a newline"),
            (2, 29, "Newline expected before closing parenthesis"),
            (2, 38, "Expected a single space before body block"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature which is greater then the max line length then reformat to a multiline signature
    #[test]
    fn given_a_single_line_function_signature_which_is_greater_then_the_max_line_length_then_refo() {
        let code = r#"// Max line length marker:           #
fun f(a: Any, b: Any, c: Any): String {
    // body
}"#;
        let formattedcode = r#"// Max line length marker:           #
fun f(
    a: Any,
    b: Any,
    c: Any
): String {
    // body
}"#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[
            (2, 7, "Newline expected after opening parenthesis"),
            (2, 15, "Parameter should start on a newline"),
            (2, 23, "Parameter should start on a newline"),
            (2, 29, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature which is smaller than or equal to the max line length, and the function is followed by a body expression, then do not change the signature
    #[test]
    fn given_a_single_line_function_signature_which_is_smaller_than_or_equal_to_the_max_line_leng_2() {
        let code = r#"// Max line length marker:                  #
fun f(string: String): String = "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Given a single line function signature which is smaller than or equal to the max line length, and the function is followed by a body expression which does not fit on that same line, then do not change the signature but wrap the expression body
    #[test]
    fn given_a_single_line_function_signature_which_is_smaller_than_or_equal_to_the_max_line_leng_3() {
        let code = r#"// Max line length marker:                 #
fun f(string: String): String = "some-result""#;
        let formattedcode = r#"// Max line length marker:                 #
fun f(string: String): String =
    "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[(2, 33, "Newline expected before expression body")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature and max-line-length is not set then do not rewrite a multiline signature
    #[test]
    fn given_a_single_line_function_signature_and_max_line_length_is_not_set_then_do_not_rewrite() {
        let code = r#"// No max line length marker!
fun f(string: String): String = string.uppercase(Locale.getDefault())"#;
        let t = fs(code);
        t.assert_no_violations();
    }

    /// Given a single line function signature with a length greater than the max line length then reformat to multiline signature
    #[test]
    fn given_a_single_line_function_signature_with_a_length_greater_than_the_max_line_length_then() {
        let code = r#"// Max line length marker:        #
fun f(a: Any, b: Any, c: Any): String = "some-result""#;
        let formattedcode = r#"// Max line length marker:        #
fun f(
    a: Any,
    b: Any,
    c: Any
): String = "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[
            (2, 7, "Newline expected after opening parenthesis"),
            (2, 15, "Parameter should start on a newline"),
            (2, 23, "Parameter should start on a newline"),
            (2, 29, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature and first parameter is annotated and function signature has a length greater than the max line length then reformat to multiline signature
    #[test]
    fn given_a_single_line_function_signature_and_first_parameter_is_annotated_and_function_signa() {
        let code = r#"// Max line length marker:        #
fun f(@Foo a: Any, b: Any, c: Any): String = "some-result""#;
        let formattedcode = r#"// Max line length marker:        #
fun f(
    @Foo a: Any,
    b: Any,
    c: Any
): String = "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[
            (2, 7, "Newline expected after opening parenthesis"),
            (2, 20, "Parameter should start on a newline"),
            (2, 28, "Parameter should start on a newline"),
            (2, 34, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some function signatures containing at least one comment then do not reformat although the max line length is exceeded
    #[test]
    fn given_some_function_signatures_containing_at_least_one_comment_then_do_not_reformat_althou() {
        let code = r#"// Max line length marker:                     #
private /* some comment */ fun f1(a: Any, b: Any): String = "some-result"
private fun /* some comment */ f2(a: Any, b: Any): String = "some-result"
private fun f3 /* some comment */ (a: Any, b: Any): String = "some-result"
private fun f5(a /* some comment */: Any, b: Any): String = "some-result"
private fun f6(a: /* some comment */ Any, b: Any): String = "some-result"
private fun f7(a: Any /* some comment */, b: Any): String = "some-result"
private fun f8(a: Any, b: Any) /* some comment */: String = "some-result"
private fun f9(a: Any, b: Any): /* some comment */ String = "some-result"
private fun f10(a: Any, b: Any): String /* some comment */ = "some-result""#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 2445 - Given value-parameter-comment rule is disabled or not loaded
    #[test]
    fn issue_2445_given_value_parameter_comment_rule_is_disabled_or_not_loaded() {
        let code = r#"private fun f5(a /* some comment */: Any, b: Any): String = "some-result"
private fun f6(a: /* some comment */ Any, b: Any): String = "some-result"
private fun f7(a: Any /* some comment */, b: Any): String = "some-result""#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
        let t = fs(code);
        t.assert_no_violations();
        let t = fs(code);
        t.assert_no_violations();
    }

    /// Given a function signature with a newline between the last parameter in the parameter list and the closing parenthesis, but which does not fit on a single line then reformat to a proper multiline signature
    #[test]
    fn given_a_function_signature_with_a_newline_between_the_last_parameter_in_the_parameter_list() {
        let code = r#"// Max line length marker: #
fun f(a: Any, b: Any, c: Any
) = "some-result""#;
        let formattedcode = r#"// Max line length marker: #
fun f(
    a: Any,
    b: Any,
    c: Any
) = "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[
            (2, 7, "Newline expected after opening parenthesis"),
            (2, 15, "Parameter should start on a newline"),
            (2, 23, "Parameter should start on a newline"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature with an expression body that is missing the required space just before the expression, but which after adding this spaces no longer fits on a single line, then push the expression body to the next line
    #[test]
    fn given_a_single_line_function_signature_with_an_expression_body_that_is_missing_the_require() {
        let code = r#"// Max line length marker:                 #
fun f(a: Any, b: Any, c: Any) ="some-result""#;
        let formattedcode = r#"// Max line length marker:                 #
fun f(a: Any, b: Any, c: Any) =
    "some-result""#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[(2, 32, "Newline expected before expression body")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature with an expression body on the next line which actually fits on the same line as the function signature
    #[test]
    fn given_a_single_line_function_signature_with_an_expression_body_on_the_next_line_which_actu() {
        let code = r#"// Max line length marker:                  #
fun f(a: Any, b: Any, c: Any) =
    "some-result""#;
        let formattedcode = r#"// Max line length marker:                  #
fun f(a: Any, b: Any, c: Any) = "some-result""#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[(2, 32, "First line of body expression fits on same line as function signature")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature returning a lambda which not entire fits on the same line, then push the lambda to the next line
    #[test]
    fn given_a_single_line_function_signature_returning_a_lambda_which_not_entire_fits_on_the_sam() {
        let code = r#"// Max line length marker:                             #                                                                                                    #
fun foo(bar: String): (String) -> Boolean = { it == bar }"#;
        let formattedcode = r#"// Max line length marker:                             #                                                                                                    #
fun foo(bar: String): (String) -> Boolean =
    { it == bar }"#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[(2, 45, "Newline expected before expression body")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature returning a lambda on the next line which actually fits on the same line as the function signature
    #[test]
    fn given_a_single_line_function_signature_returning_a_lambda_on_the_next_line_which_actually() {
        let code = r#"// Max line length marker:                              #                                                                                                    #
fun foo(bar: String): (String) -> Boolean =
    { it == bar }"#;
        let formattedcode = r#"// Max line length marker:                              #                                                                                                    #
fun foo(bar: String): (String) -> Boolean = { it == bar }"#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[(2, 44, "First line of body expression fits on same line as function signature")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function without parameters but with at least one space between the parenthesis then reformat to a proper single line signature
    #[test]
    fn given_a_function_without_parameters_but_with_at_least_one_space_between_the_parenthesis_th() {
        let code = r#"fun f( ) = "some-result""#;
        let formattedcode = r#"fun f() = "some-result""#;
        let t = fs(code);
        t.assert_violations(&[(1, 7, "No whitespace expected in empty parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function without parameters but with at least one newline between the parenthesis then reformat to a proper single line signature
    #[test]
    fn given_a_function_without_parameters_but_with_at_least_one_newline_between_the_parenthesis() {
        let code = r#"fun f(

) = "some-result""#;
        let formattedcode = r#"fun f() = "some-result""#;
        let t = fs(code);
        t.assert_violations(&[(1, 7, "No whitespace expected in empty parameter list")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline function signature which actually fits on a single line but for which the expression body does not fit at that same line then reformat the signature and wrap the body expression to the next line
    #[test]
    fn given_a_multiline_function_signature_which_actually_fits_on_a_single_line_but_for_which_th() {
        let code = r#"// Max line length marker:                 #
// Entire signature is just one character too long to fit on a single line
// ...a: Any, b: Any, c: Any) = "some-result"
fun f(
    a: Any,
    b: Any,
    c: Any
) = "some-result""#;
        let formattedcode = r#"// Max line length marker:                 #
// Entire signature is just one character too long to fit on a single line
// ...a: Any, b: Any, c: Any) = "some-result"
fun f(a: Any, b: Any, c: Any) =
    "some-result""#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[
            (5, 5, "No whitespace expected between opening parenthesis and first parameter name"),
            (6, 5, "Single whitespace expected before parameter"),
            (7, 5, "Single whitespace expected before parameter"),
            (7, 11, "No whitespace expected between last parameter and closing parenthesis"),
            (8, 5, "Newline expected before expression body"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class with a multiline function signature which actually fits on a single line but for which the expression body does not fit at that same line then reformat the signature and wrap the body expression to the next line
    #[test]
    fn given_a_class_with_a_multiline_function_signature_which_actually_fits_on_a_single_line_but() {
        let code = r#"// Max line length marker:                   #
// Entire signature is just one character too long to fit on a single line
//  fun(a: Any, b: Any, c: Any) = "some-result"
class Foo {
    fun f(
        a: Any,
        b: Any,
        c: Any
    ) = "some-result"
}"#;
        let formattedcode = r#"// Max line length marker:                   #
// Entire signature is just one character too long to fit on a single line
//  fun(a: Any, b: Any, c: Any) = "some-result"
class Foo {
    fun f(a: Any, b: Any, c: Any) =
        "some-result"
}"#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[
            (6, 9, "No whitespace expected between opening parenthesis and first parameter name"),
            (7, 9, "Single whitespace expected before parameter"),
            (8, 9, "Single whitespace expected before parameter"),
            (8, 15, "No whitespace expected between last parameter and closing parenthesis"),
            (9, 9, "Newline expected before expression body"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature having too many parameters then do reformat as multiline signature > Given a single line function signature which is smaller than or equal to the max line length but having too many parameters then do reformat as multiline signature
    #[test]
    fn given_a_single_line_function_signature_having_too_many_parameters_then_do_reformat_as_mult() {
        let code = r#"// Max line length marker:            #
fun f(a: Any, b: Any, c: Any): String {
    // body
}"#;
        let formattedcode = r#"// Max line length marker:            #
fun f(
    a: Any,
    b: Any,
    c: Any
): String {
    // body
}"#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "2");
        t.assert_violations(&[
            (2, 7, "Newline expected after opening parenthesis"),
            (2, 15, "Parameter should start on a newline"),
            (2, 23, "Parameter should start on a newline"),
            (2, 29, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature having too many parameters then do reformat as multiline signature > Given a single line function signature and max line length not set but having too many parameters then do reformat as multiline signature
    #[test]
    fn given_a_single_line_function_signature_having_too_many_parameters_then_do_reformat_as_mult_2() {
        let code = r#"fun f(a: Any, b: Any, c: Any): String {
    // body
}"#;
        let formattedcode = r#"fun f(
    a: Any,
    b: Any,
    c: Any
): String {
    // body
}"#;
        let t = fs(code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "2");
        t.assert_violations(&[
            (1, 7, "Newline expected after opening parenthesis"),
            (1, 15, "Parameter should start on a newline"),
            (1, 23, "Parameter should start on a newline"),
            (1, 29, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function declaration without default implementation in an interface
    #[test]
    fn given_a_function_declaration_without_default_implementation_in_an_interface() {
        let code = r#"// Max line length marker:        #                                                                                                       #
interface Foo {
    fun foo(a: Any, b: Any): String
}"#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_no_violations();
    }

    /// Given an abstract function declaration
    #[test]
    fn given_an_abstract_function_declaration() {
        let code = r#"// Max line length marker:                 #                                                                                                       #
abstract class Foo {
    abstract fun foo(a: Any, b: Any): String
}"#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_no_violations();
    }

    /// CleanUpByRelatedRules > Given a nullable type with a space before the quest then remove this space
    #[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
    fn cleanupbyrelatedrules_given_a_nullable_type_with_a_space_before_the_quest_then_remove_this() {
        let code = r#"fun String  ?.f1() = "some-result"
fun List<String  ?>.f2() = "some-result"
fun f3(string: String  ?) = "some-result"
fun f4(string: List<String  ?>) = "some-result"
fun f5(): String  ? = "some-result"
fun f6(): List<String  ?> = listOf("some-result", null)
fun f7(): List<String>  ? = null"#;
        let formattedcode = r#"fun String?.f1() = "some-result"
fun List<String?>.f2() = "some-result"
fun f3(string: String?) = "some-result"
fun f4(string: List<String?>) = "some-result"
fun f5(): String? = "some-result"
fun f6(): List<String?> = listOf("some-result", null)
fun f7(): List<String>? = null"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = fs(code);
        t.assert_no_violations();
        t.assert_formatted(formattedcode);
    }

    /// CleanUpByRelatedRules > Given a function signature contains redundant spaces then ensure that those are removed before running the function signature rule
    #[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
    fn cleanupbyrelatedrules_given_a_function_signature_contains_redundant_spaces_then_ensure_tha() {
        let code = r#"private  fun f1() = "some-result"
fun f2  () = "some-result"
fun f3(  a: Any) = "some-result"
fun f4(a  : Any) = "some-result"
fun f5(a:  Any) = "some-result"
fun f6(a: Any  , b: Any) = "some-result"
fun f7(a: Any,  b: Any) = "some-result"
fun f8(a: Any, b: Any  ) = "some-result"
fun f9(  vararg a: Any) = "some-result"
fun f10(vararg  a: Any) = "some-result"
fun f11()  = "some-result"
fun f12()  : String = "some-result"
fun f13():  String = "some-result"
fun f14(): String  = "some-result"
fun f15() =  "some-result"
fun <  T> f16(t: T) = "some-result"
fun <T>  f17(t: T) = "some-result"
fun <T  , U> f18(t: T, u: U) = "some-result"
fun <T,  U> f19(t: T, u: U) = "some-result"
fun <T, U  > f20(t: T) = "some-result"
fun Map<  Any, Any>.f21(a: Any, b: Any) = "some-result"
fun Map<Any  , Any>.f22(a: Any, b: Any) = "some-result"
fun Map<Any,  Any>.f23(a: Any, b: Any) = "some-result"
fun Map<Any, Any  >.f24(a: Any, b: Any) = "some-result"
fun Map<Any, Any>  .f25(a: Any, b: Any) = "some-result"
fun f26(block: (  T) -> String) = "some-result"
fun f27(block: (T  ) -> String) = "some-result"
fun f28(block: (T)  -> String) = "some-result"
fun f29(block: (T) ->  String) = "some-result""#;
        let formattedcode = r#"private fun f1() = "some-result"
fun f2() = "some-result"
fun f3(a: Any) = "some-result"
fun f4(a: Any) = "some-result"
fun f5(a: Any) = "some-result"
fun f6(a: Any, b: Any) = "some-result"
fun f7(a: Any, b: Any) = "some-result"
fun f8(a: Any, b: Any) = "some-result"
fun f9(vararg a: Any) = "some-result"
fun f10(vararg a: Any) = "some-result"
fun f11() = "some-result"
fun f12(): String = "some-result"
fun f13(): String = "some-result"
fun f14(): String = "some-result"
fun f15() = "some-result"
fun <T> f16(t: T) = "some-result"
fun <T> f17(t: T) = "some-result"
fun <T, U> f18(t: T, u: U) = "some-result"
fun <T, U> f19(t: T, u: U) = "some-result"
fun <T, U> f20(t: T) = "some-result"
fun Map<Any, Any>.f21(a: Any, b: Any) = "some-result"
fun Map<Any, Any>.f22(a: Any, b: Any) = "some-result"
fun Map<Any, Any>.f23(a: Any, b: Any) = "some-result"
fun Map<Any, Any>.f24(a: Any, b: Any) = "some-result"
fun Map<Any, Any>.f25(a: Any, b: Any) = "some-result"
fun f26(block: (T) -> String) = "some-result"
fun f27(block: (T) -> String) = "some-result"
fun f28(block: (T) -> String) = "some-result"
fun f29(block: (T) -> String) = "some-result""#;
        // ignored (additional rule): .addAdditionalRuleProviders(...)
        let t = fs(code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[
            (3, 10, "No whitespace expected between opening parenthesis and first parameter name"),
            (7, 17, "Single whitespace expected before parameter"),
            (8, 22, "No whitespace expected between last parameter and closing parenthesis"),
            (9, 10, "No whitespace expected between opening parenthesis and first parameter name"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// CleanUpByRelatedRules > Given a function signature missing required spaces then ensure that those are added before running the function signature rule
    #[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
    fn cleanupbyrelatedrules_given_a_function_signature_missing_required_spaces_then_ensure_that() {
        let code = r#"fun f1(a:Any) = "some-result"
fun f2(a: Any,b: Any) = "some-result"
fun f3()= "some-result"
fun f4():String = "some-result"
fun f5(): String= "some-result"
fun f6() ="some-result"
fun <T>f7(t: T) = "some-result"
fun <T,U> f8(t: T, u: U) = "some-result"
fun Map<Any,Any>.f9(a: Any, b: Any) = "some-result"
fun f10(block: (T)-> String) = "some-result"
fun f11(block: (T) ->String) = "some-result""#;
        let formattedcode = r#"fun f1(a: Any) = "some-result"
fun f2(a: Any, b: Any) = "some-result"
fun f3() = "some-result"
fun f4(): String = "some-result"
fun f5(): String = "some-result"
fun f6() = "some-result"
fun <T> f7(t: T) = "some-result"
fun <T, U> f8(t: T, u: U) = "some-result"
fun Map<Any, Any>.f9(a: Any, b: Any) = "some-result"
fun f10(block: (T) -> String) = "some-result"
fun f11(block: (T) -> String) = "some-result""#;
        // ignored (additional rule): .addAdditionalRuleProviders(...)
        let t = fs(code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_violations(&[(2, 15, "Single whitespace expected before parameter")]);
        t.assert_formatted(formattedcode);
    }

    /// Given that the function signature and a single line body expression body fit on the same line then do not reformat function signature or body expression
    #[test]
    fn given_that_the_function_signature_and_a_single_line_body_expression_body_fit_on_the_same_l() {
        for wrapping in ["default", "multiline"] {
            let code = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String = "some-result""#;
            fs(code)
                .set_max_line_length()
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", wrapping)
                .assert_no_violations();
        }
    }

    /// Given that the function signature and a single line body expression body fit on the same line then do not reformat function signature but move the body expression to a separate line
    #[test]
    fn given_that_the_function_signature_and_a_single_line_body_expression_body_fit_on_the_same_l_2() {
        let code = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String = "some-result""#;
        let formattedcode = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String =
    "some-result""#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = fs(code)
            .set_max_line_length()
            .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
            .prop("functionBodyExpressionWrapping", "always");
        t.assert_violations(&[(2, 33, "Newline expected before expression body")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2827 - Given that no max_line_length set, and the function signature is a single line body expression body that does fit on the same line then wrap the body expression to a separate line
    #[test]
    fn issue_2827_given_that_no_max_line_length_set_and_the_function_signature_is_a_single_line_b() {
        {
            // codeStyleValue = 'CODESTYLE:android_studio'
            let code = r#"fun f1(a: Any, b: Any): String = "some-result"
fun f2(a: Any, b: Any) = "some-result""#;
            let formattedcode = r#"fun f1(a: Any, b: Any): String =
    "some-result"
fun f2(a: Any, b: Any) =
    "some-result""#;
            // ignored (additional rule): .addAdditionalRuleProvider(...)
            let t = fs_style(code, "android_studio")
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", "always");
            t.assert_violations(&[
                (1, 34, "Newline expected before expression body"),
                (2, 26, "Newline expected before expression body"),
            ]);
            t.assert_formatted(formattedcode);
        }
        {
            // codeStyleValue = 'CODESTYLE:intellij_idea'
            let code = r#"fun f1(a: Any, b: Any): String = "some-result"
fun f2(a: Any, b: Any) = "some-result""#;
            let formattedcode = r#"fun f1(a: Any, b: Any): String =
    "some-result"
fun f2(a: Any, b: Any) =
    "some-result""#;
            // ignored (additional rule): .addAdditionalRuleProvider(...)
            let t = fs_style(code, "intellij_idea")
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", "always");
            t.assert_violations(&[
                (1, 34, "Newline expected before expression body"),
                (2, 26, "Newline expected before expression body"),
            ]);
            t.assert_formatted(formattedcode);
        }
        {
            // codeStyleValue = 'CODESTYLE:ktlint_official'
            let code = r#"fun f1(a: Any, b: Any): String = "some-result"
fun f2(a: Any, b: Any) = "some-result""#;
            let formattedcode = r#"fun f1(a: Any, b: Any): String =
    "some-result"
fun f2(a: Any, b: Any) =
    "some-result""#;
            // ignored (additional rule): .addAdditionalRuleProvider(...)
            let t = fs_style(code, "ktlint_official")
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", "always");
            t.assert_violations(&[
                (1, 34, "Newline expected before expression body"),
                (2, 26, "Newline expected before expression body"),
            ]);
            t.assert_formatted(formattedcode);
        }
    }

    /// Given that the function signature and first line of a multiline body expression body fit on the same line then do not reformat the function signature, move the body expression to a separate line
    #[test]
    fn given_that_the_function_signature_and_first_line_of_a_multiline_body_expression_body_fit_o() {
        for wrapping in ["multiline", "always"] {
            let code = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String = "some-result"
    .uppercase()"#;
            let t = fs(code)
                .set_max_line_length()
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", wrapping);
            t.assert_violations(&[(2, 33, "Newline expected before expression body")]);
            // Not ported: isFormattedAs, the expected code relies on the additional IndentationRule.
        }
    }

    /// Given that the function signature and a single line body expression body fit on the same line then do reformat as single line signature
    #[test]
    fn given_that_the_function_signature_and_a_single_line_body_expression_body_fit_on_the_same_l_3() {
        for wrapping in ["default", "multiline"] {
            let code = r#"// Max line length marker:                  #
fun f(
    a: Any,
    b: Any
): String =
    "some-result""#;
            let formatted = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String = "some-result""#;
            let t = fs(code)
                .set_max_line_length()
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", wrapping);
            t.assert_violations(&[
                (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
                (4, 5, "Single whitespace expected before parameter"),
                (4, 11, "No whitespace expected between last parameter and closing parenthesis"),
                (5, 12, "First line of body expression fits on same line as function signature"),
            ]);
            t.assert_formatted(formatted);
        }
    }

    /// Given that the function signature and first line of a multi line body expression body do not fit on the same line then do reformat
    #[test]
    fn given_that_the_function_signature_and_first_line_of_a_multi_line_body_expression_body_do_n() {
        for wrapping in ["default", "multiline", "always"] {
            let code = r#"// Max line length marker:                 #
fun f(
    a: Any,
    b: Any
): String = "some-result""#;
            let formatted = r#"// Max line length marker:                 #
fun f(a: Any, b: Any): String =
    "some-result""#;
            let t = fs(code)
                .set_max_line_length()
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", wrapping);
            t.assert_violations(&[
                (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
                (4, 5, "Single whitespace expected before parameter"),
                (4, 11, "No whitespace expected between last parameter and closing parenthesis"),
                (5, 13, "Newline expected before expression body"),
            ]);
            t.assert_formatted(formatted);
        }
    }

    /// Given that the function signature and the first line of a multi line body expression body fit on the same line then reformat to single line signature but keep body expression on separate line
    #[test]
    fn given_that_the_function_signature_and_the_first_line_of_a_multi_line_body_expression_body() {
        for wrapping in ["multiline", "always"] {
            let code = r#"// Max line length marker:                  #
fun f(
    a: Any,
    b: Any
): String =
    "some-result"
        .trim()"#;
            let formatted = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String =
    "some-result"
        .trim()"#;
            let t = fs(code)
                .set_max_line_length()
                .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
                .prop("functionBodyExpressionWrapping", wrapping);
            t.assert_violations(&[
                (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
                (4, 5, "Single whitespace expected before parameter"),
                (4, 11, "No whitespace expected between last parameter and closing parenthesis"),
            ]);
            t.assert_formatted(formatted);
        }
    }

    /// Given that the function signature and first line of a multiline body expression body fit on the same line then do reformat as single line signature
    #[test]
    fn given_that_the_function_signature_and_first_line_of_a_multiline_body_expression_body_fit_o_2() {
        let code = r#"// Max line length marker:                  #
fun f(
    a: Any,
    b: Any
): String =
    "some-result"
        .uppercase()"#;
        let t = fs(code)
            .set_max_line_length()
            .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
            .prop("functionBodyExpressionWrapping", "default");
        t.assert_violations(&[
            (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
            (4, 5, "Single whitespace expected before parameter"),
            (4, 11, "No whitespace expected between last parameter and closing parenthesis"),
            (5, 12, "First line of body expression fits on same line as function signature"),
        ]);
        // Not ported: isFormattedAs, the expected code relies on the additional IndentationRule.
    }

    /// Given that the function signature and first line of a multiline body expression body fit on the same line then do reformat as single line signature, keep the body expression on a separate line
    #[test]
    fn given_that_the_function_signature_and_first_line_of_a_multiline_body_expression_body_fit_o_3() {
        let code = r#"// Max line length marker:                  #
fun f(
    a: Any,
    b: Any
): String =
    "some-result"
        .uppercase()"#;
        let formatted = r#"// Max line length marker:                  #
fun f(a: Any, b: Any): String =
    "some-result"
        .uppercase()"#;
        let t = fs(code)
            .set_max_line_length()
            .prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")
            .prop("functionBodyExpressionWrapping", "always");
        t.assert_violations(&[
            (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
            (4, 5, "Single whitespace expected before parameter"),
            (4, 11, "No whitespace expected between last parameter and closing parenthesis"),
        ]);
        t.assert_formatted(formatted);
    }

    /// Given a multiline function signature without explicit return type and start of body expression on next line then keep first line of body expression body on the same line as the last line of the function signature
    #[test]
    fn given_a_multiline_function_signature_without_explicit_return_type_and_start_of_body_expres() {
        for wrapping in ["default", "multiline"] {
            let code = r#"// Max line length marker:       #
fun functionSignatureTooLongForSingleLine(
    a: Any,
    b: Any
) =
    "some-result"
        .uppercase()"#;
            let t = fs(code).set_max_line_length().prop("functionBodyExpressionWrapping", wrapping);
            t.assert_violations(&[(5, 4, "First line of body expression fits on same line as function signature")]);
            // Not ported: isFormattedAs, the expected code relies on the additional IndentationRule.
        }
    }

    /// Given a multiline function signature without explicit return type and start of body expression on same line as last line of function signature then do not reformat
    #[test]
    fn given_a_multiline_function_signature_without_explicit_return_type_and_start_of_body_expres_2() {
        for wrapping in ["default", "multiline"] {
            let code = r#"// Max line length marker:       #
fun functionSignatureTooLongForSingleLine(
    a: Any,
    b: Any
) = "some-result"
    .uppercase()"#;
            fs(code).set_max_line_length().prop("functionBodyExpressionWrapping", wrapping).assert_no_violations();
        }
    }

    /// Issue 2872 - Given that expression bodies have to be wrapped always, a multiline function signature without explicit return type and start of body expression on same line as last line of function signature then do reformat
    #[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
    fn issue_2872_given_that_expression_bodies_have_to_be_wrapped_always_a_multiline_function_sig() {
        let code = r#"// Max line length marker:       #
fun functionSignatureTooLongForSingleLine(
    a: Any,
    b: Any
) = "some-result"
    .uppercase()"#;
        let formattedcode = r#"// Max line length marker:       #
fun functionSignatureTooLongForSingleLine(
    a: Any,
    b: Any
) =
    "some-result"
        .uppercase()"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = fs(code).set_max_line_length().prop("functionBodyExpressionWrapping", "always");
        t.assert_violations(&[(5, 5, "Newline expected before expression body")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature with an annotated parameter > Given ktlint_official code style
    #[test]
    fn given_a_single_line_function_signature_with_an_annotated_parameter_given_ktlint_official_c() {
        let code = r#"fun foo(a: Int, @Bar bar: String, b: Int) = "some-result""#;
        let formattedcode = r#"fun foo(
    a: Int,
    @Bar bar: String,
    b: Int
) = "some-result""#;
        let t = fs_style(code, "ktlint_official");
        t.assert_violations(&[
            (1, 9, "Newline expected after opening parenthesis"),
            (1, 17, "Parameter should start on a newline"),
            (1, 35, "Parameter should start on a newline"),
            (1, 41, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a single line function signature with an annotated parameter > Given non-ktlint_official code style
    #[test]
    fn given_a_single_line_function_signature_with_an_annotated_parameter_given_non_ktlint_offici() {
        {
            // codeStyle = 'CODESTYLE:android_studio'
            let code = r#"fun foo(a: Int, @Bar bar: String, b: Int) = "some-result""#;
            let t = fs_style(code, "android_studio");
            t.assert_no_violations();
        }
        {
            // codeStyle = 'CODESTYLE:intellij_idea'
            let code = r#"fun foo(a: Int, @Bar bar: String, b: Int) = "some-result""#;
            let t = fs_style(code, "intellij_idea");
            t.assert_no_violations();
        }
    }

    /// Given a function signature with an annotated parameter and the annotation is on a separate line then reformat it as a multiline signature
    #[test]
    fn given_a_function_signature_with_an_annotated_parameter_and_the_annotation_is_on_a_separate() {
        let code = r#"// Max line length marker:                #
fun foo(@Bar
    bar: String) = "some-result""#;
        let formattedcode = r#"// Max line length marker:                #
fun foo(
    @Bar
    bar: String
) = "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_violations(&[
            (2, 9, "Newline expected after opening parenthesis"),
            (3, 16, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1527 - Given a function signature with an expression body which does not fit on the same line as the signature then do not reformat
    #[test]
    fn issue_1527_given_a_function_signature_with_an_expression_body_which_does_not_fit_on_the_sa() {
        let code = r#"// Max line length marker:        #
fun foo(bar: String) =
    "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 1690 - Given a function preceded by an annotation array
    #[test]
    fn issue_1690_given_a_function_preceded_by_an_annotation_array() {
        let code = r#"// Max line length marker:                   #
internal fun foo1(foo1: Foo, foo2: Foo): Foo =
    "foooooooooooooooooooooooooooooooooooooo"

@Bar
internal fun foo2(foo1: Foo, foo2: Foo): Foo =
    "foooooooooooooooooooooooooooooooooooooo"

@[Bar]
internal fun foo2(foo1: Foo, foo2: Foo): Foo =
    "foooooooooooooooooooooooooooooooooooooo"

@[Bar1 Bar2 Bar3 Bar4 Bar5 Bar6 Bar7 Bar8 Bar9]
internal fun foo2(foo1: Foo, foo2: Foo): Foo =
    "foooooooooooooooooooooooooooooooooooooo"

@[Bar1 // some comment
Bar2]
internal fun foo2(foo1: Foo, foo2: Foo): Foo =
    "foooooooooooooooooooooooooooooooooooooo""#;
        let t = fs(code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_no_violations();
    }

    /// Issue 1773 - Given a unction signature without parameters exceeding the max line length > Given a function name between backticks and expression body
    #[test]
    fn issue_1773_given_a_unction_signature_without_parameters_exceeding_the_max_line_length_give() {
        let code = r#"// Max line length marker:                #
fun `a very long function name as found in a test case`() =
    "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 1773 - Given a unction signature without parameters exceeding the max line length > Given a function name not between backticks and expression body
    #[test]
    fn issue_1773_given_a_unction_signature_without_parameters_exceeding_the_max_line_length_give_2() {
        let code = r#"// Max line length marker:                #
fun aVeryLongFunctionNameAsFoundInATestCase() =
    "some-result""#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 1773 - Given a unction signature without parameters exceeding the max line length > Given a function name not between backticks and a return type and body block
    #[test]
    fn issue_1773_given_a_unction_signature_without_parameters_exceeding_the_max_line_length_give_3() {
        let code = r#"// Max line length marker:                        #
fun aVeryLongFunctionNameAsFoundInATestCase(): String {
    return "some-result"
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a null property then the property mapper returns null
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq() {
        // "Given a null property then the property mapper returns null": a missing wrapper property means the wrapper
        // default (2147483647, i.e. never force).
        assert_eq!(
            super::parse_force_multiline_threshold(&crate::config::Config::empty().str_or("x", "2147483647")),
            i32::MAX as usize
        );
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a property which is unset then the property mapper returns max integer which is set as the default value
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq_2() {
        // Given a property which is unset then the property mapper returns max integer
        assert_eq!(super::parse_force_multiline_threshold("unset"), i32::MAX as usize);
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a valid string value then the property mapper returns the integer value
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq_3() {
        // Given a valid string value then the property mapper returns the integer value
        assert_eq!(super::parse_force_multiline_threshold("123"), 123);
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a negative value then the property mapper throws and exception
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq_4() {
        // Deviation: ktlint throws for a negative value; the port treats it as unset.
        assert_eq!(super::parse_force_multiline_threshold("-1"), i32::MAX as usize);
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a value bigger than max integer then the property mapper throws and exception
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq_5() {
        // Deviation: ktlint throws for a value bigger than max integer; the port treats it as unset.
        assert_eq!(super::parse_force_multiline_threshold(&(1i64 + i32::MAX as i64).to_string()), i32::MAX as usize);
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a invalid string value then the property mapper returns the integer value
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq_6() {
        // Deviation: ktlint throws for an invalid string value; the port treats it as unset.
        assert_eq!(super::parse_force_multiline_threshold("some-invalid-value"), i32::MAX as usize);
    }

    /// Property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than > Given a property with an integer value than write that property
    #[test]
    fn property_ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_eq_7() {
        // "Given a property with an integer value than write that property" tests ktlint's property writer, which has no
        // counterpart here; the parsed values round-trip instead.
        assert_eq!(super::parse_force_multiline_threshold("1"), 1);
        assert_eq!(super::parse_force_multiline_threshold(&i32::MAX.to_string()), i32::MAX as usize);
    }

    /// Given the ktlint_official code style then avoid wrapping of parameters by overriding property ktlint_function_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than
    #[test]
    fn given_the_ktlint_official_code_style_then_avoid_wrapping_of_parameters_by_overriding_prope() {
        let code = r#"fun f(a: Any, b: Any, c: Any): String {
    // body
}"#;
        let t = fs_style(code, "ktlint_official").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
        t.assert_no_violations();
    }

    /// Issue 2043 - Given a function signature with an expression body that is an annotated expression then do not reformat to single line function signature
    #[test]
    fn issue_2043_given_a_function_signature_with_an_expression_body_that_is_an_annotated_express() {
        let code = r#"// Max line length marker:                                                    #
fun foo1(bar: String): String =
    @Bar
    bar
fun foo2(bar: String): String =
    @Bar bar"#;
        let t = fs(code).set_max_line_length().prop("functionBodyExpressionWrapping", "default");
        t.assert_no_violations();
    }

    /// Issue 2592 - Given a function signature with an expression body that is multiline raw string literal then do not join the first leaf with the function signature
    #[test]
    fn issue_2592_given_a_function_signature_with_an_expression_body_that_is_multiline_raw_string() {
        let code = r#"// Max line length marker:        #
fun foo1(): String =
    """
    some text
    """.trimIndent()
fun foo2() =
    """
    some text
    """.trimIndent()"#;
        let t = fs(code).set_max_line_length().prop("functionBodyExpressionWrapping", "default");
        t.assert_no_violations();
    }

    /// Issue 2592 - Given a multiline function signature with an expression body that is multiline raw string literal then do join the first leaf with the function signature
    #[test]
    fn issue_2592_given_a_multiline_function_signature_with_an_expression_body_that_is_multiline() {
        let code = r#"// Max line length marker:        #
fun foo(
    foo: Foo,
    bar: Bar,
) =
    """
    some text
    """.trimIndent()"#;
        let formattedcode = r#"// Max line length marker:        #
fun foo(
    foo: Foo,
    bar: Bar,
) = """
    some text
    """.trimIndent()"#;
        let t = fs(code).set_max_line_length().prop("functionBodyExpressionWrapping", "default");
        t.assert_violations(&[(5, 4, "First line of body expression fits on same line as function signature")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2800 - Given a function signature with a context receiver > Issue 2800 - Given context receiver on a separate line then ignore the context receiver before rewriting the signature
    #[test]
    fn issue_2800_given_a_function_signature_with_a_context_receiver_issue_2800_given_context_rec() {
        let code = r#"// Max line length marker:           #
context(Foo)
fun barrrrrrrrrrrrrr(string: String) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 2800 - Given a function signature with a context receiver > Issue 2800 - Given context receiver on a separate line, followed by a comment on separate line then ignore the context receiver and comment before rewriting the signature
    #[test]
    fn issue_2800_given_a_function_signature_with_a_context_receiver_issue_2800_given_context_rec_2() {
        let code = r#"// Max line length marker:           #
context(Foo)
// some comment
fun barrrrrrrrrrrrrr(string: String) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 2800 - Given a function signature with a context receiver > Issue 2800 - Given context receiver on a separate line, followed by an EOL comment then ignore the context receiver and comment before rewriting the signature
    #[test]
    fn issue_2800_given_a_function_signature_with_a_context_receiver_issue_2800_given_context_rec_3() {
        let code = r#"// Max line length marker:           #
context(Foo) // some comment
fun barrrrrrrrrrrrrr(string: String) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 2800 - Given a function signature with a context receiver > Issue 2800 - Given context receiver on same line then take the context receiver into account when rewriting the signature
    #[test]
    fn issue_2800_given_a_function_signature_with_a_context_receiver_issue_2800_given_context_rec_4() {
        let code = r#"// Max line length marker:          #
context(Foo) fun bar(string: String) {
   println(string)
}"#;
        let formattedcode = r#"// Max line length marker:          #
context(Foo) fun bar(
    string: String
) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_formatted(formattedcode);
        t.assert_violations(&[
            (2, 22, "Newline expected after opening parenthesis"),
            (2, 36, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 3018 - Given a function signature with a context parameter > Issue 2800 - Given context parameter on a separate line then ignore the context parameter before rewriting the signature
    #[test]
    fn issue_3018_given_a_function_signature_with_a_context_parameter_issue_2800_given_context_pa() {
        let code = r#"// Max line length marker:           #
context(_: Foo)
fun barrrrrrrrrrrrrr(string: String) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 3018 - Given a function signature with a context parameter > Issue 2800 - Given context parameter on a separate line, followed by a comment on separate line then ignore the context parameter and comment before rewriting the signature
    #[test]
    fn issue_3018_given_a_function_signature_with_a_context_parameter_issue_2800_given_context_pa_2() {
        let code = r#"// Max line length marker:           #
context(_: Foo)
// some comment
fun barrrrrrrrrrrrrr(string: String) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 3018 - Given a function signature with a context parameter > Issue 2800 - Given context parameter on a separate line, followed by an EOL comment then ignore the context parameter and comment before rewriting the signature
    #[test]
    fn issue_3018_given_a_function_signature_with_a_context_parameter_issue_2800_given_context_pa_3() {
        let code = r#"// Max line length marker:           #
context(_: Foo) // some comment
fun barrrrrrrrrrrrrr(string: String) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_no_violations();
    }

    /// Issue 3018 - Given a function signature with a context parameter > Issue 2800 - Given context parameter on same line then take the context parameter into account when rewriting the signature
    #[test]
    fn issue_3018_given_a_function_signature_with_a_context_parameter_issue_2800_given_context_pa_4() {
        let code = r#"// Max line length marker:          #
context(_: Foo) fun bar(string: String) {
   println(string)
}"#;
        let formattedcode = r#"// Max line length marker:          #
context(_: Foo) fun bar(
    string: String
) {
   println(string)
}"#;
        let t = fs(code).set_max_line_length();
        t.assert_formatted(formattedcode);
        t.assert_violations(&[
            (2, 25, "Newline expected after opening parenthesis"),
            (2, 39, "Newline expected before closing parenthesis"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
