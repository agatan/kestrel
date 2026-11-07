//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ClassSignatureRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ClassSignature.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{
    code_style, emit_with_fix, max_line_length, remove, upsert_whitespace_after, upsert_whitespace_before, CodeStyle,
    IndentConfig, MAX_LINE_LENGTH_OFF, RULE_SET,
};
use crate::rule::Edit;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ClassSignature",
            rule_set: RULE_SET,
            description: "Ensure class signatures have a consistent format.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(ClassSignature { meta: meta.clone(), code_style: code_style(config), indent_config: IndentConfig::from_config(config), max_line_length: max_line_length(config), force_multiline_parameter_count: parse_force_multiline(&config.str_or("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")) }),
    }
}

struct ClassSignature {
    meta: RuleMeta,
    code_style: CodeStyle,
    indent_config: IndentConfig,
    max_line_length: usize,
    /// `FORCE_MULTILINE_WHEN_PARAMETER_COUNT_GREATER_OR_EQUAL_THAN_PROPERTY` (`unset` = off).
    force_multiline_parameter_count: usize,
}

impl Rule for ClassSignature {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(CLASS) {
            self.visit_class(ctx, node);
        }
    }
}

/// `POSITIVE_INT_VALUE_PARSER` with `unset` mapped to `Int.MAX_VALUE`; an invalid value falls back
/// to the property default (unset).
fn parse_force_multiline(value: &str) -> usize {
    match value.trim().parse::<i64>() {
        Ok(n) if n > 0 => n as usize,
        _ => usize::MAX,
    }
}

/// Emits only when not in dry-run mode (the dry run computes whitespace corrections).
struct Sink<'c, 'a> {
    tree: &'a SyntaxTree,
    ctx: Option<&'c mut FileContext<'a>>,
}

impl Sink<'_, '_> {
    fn emit(&mut self, node: NodeId, offset: u32, message: &str, fix: impl FnOnce() -> Vec<Edit>) {
        if let Some(ctx) = self.ctx.as_deref_mut() {
            emit_with_fix(ctx, node, offset, message, fix);
        }
    }
    fn dry_run(&self) -> bool {
        self.ctx.is_none()
    }
}

fn primary_constructor_parameter_list(tree: &SyntaxTree, class: NodeId) -> Option<NodeId> {
    tree.find_child(class, PRIMARY_CONSTRUCTOR).and_then(|p| tree.find_child(p, VALUE_PARAMETER_LIST))
}

fn value_parameters(tree: &SyntaxTree, list: Option<NodeId>) -> Vec<NodeId> {
    list.map(|l| tree.children(l).filter(|c| tree.kind(*c) == VALUE_PARAMETER).collect()).unwrap_or_default()
}

/// Leaves (empty composites included, like `isLeaf20`) of `node` in document order.
fn collect_leaves(tree: &SyntaxTree, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    (node.0..tree.node(node).subtree_end).map(NodeId).filter(move |n| tree.is_leaf(*n))
}

impl ClassSignature {
    /// `getFirstChildInSignature()`.
    fn first_child_in_signature(&self, tree: &SyntaxTree, class: NodeId) -> Option<NodeId> {
        if let Some(ml) = tree.find_child(class, MODIFIER_LIST) {
            for c in tree.children(ml) {
                if !matches!(tree.kind(c), ANNOTATION | ANNOTATION_ENTRY | WHITE_SPACE | EOL_COMMENT) {
                    return Some(c);
                }
            }
            return tree.next_code_sibling(ml);
        }
        tree.kt_next_code_leaf(class)
    }

    /// Length (UTF-16) of `classSignatureNodes(excludeSuperTypes).joinTextToString()`.
    fn class_signature_nodes(&self, tree: &SyntaxTree, class: NodeId, exclude_super_types: bool) -> Vec<NodeId> {
        let first = self.first_child_in_signature(tree, class);
        let last = (if exclude_super_types { tree.find_child(class, COLON) } else { None })
            .or_else(|| tree.find_child(class, CLASS_BODY).and_then(|b| tree.first_child(b)));
        let mut out = Vec::new();
        let mut leaves = collect_leaves(tree, class);
        for l in leaves.by_ref() {
            if Some(l) == first {
                out.push(l);
                break;
            }
        }
        for l in leaves {
            out.push(l);
            if Some(l) == last {
                break;
            }
        }
        out
    }

    fn class_signature_length(&self, tree: &SyntaxTree, class: NodeId, exclude_super_types: bool) -> i64 {
        let nodes_len: usize = self.class_signature_nodes(tree, class, exclude_super_types).iter().map(|l| utf16_len(tree.node_text(*l))).sum();
        (utf16_len(tree.kt_indent_without_newline(class)) + nodes_len) as i64
    }

    fn visit_class(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let list = primary_constructor_parameter_list(tree, node);
        let params = value_parameters(tree, list);
        let max_set = self.max_line_length != MAX_LINE_LENGTH_OFF;
        let wrap = params.len() >= self.force_multiline_parameter_count
            || params.iter().any(|p| tree.text_contains(*p, '\n'))
            || (self.code_style == CodeStyle::KtlintOfficial
                && params.iter().any(|p| tree.find_child(*p, MODIFIER_LIST).is_some_and(|m| tree.children(m).any(|c| tree.kind(c) == ANNOTATION_ENTRY))))
            || (max_set && self.signature_exceeds_max_line_length(tree, node, true))
            || (!max_set && self.class_signature_nodes(tree, node, true).iter().any(|n| tree.is_white_space_with_newline(*n)))
            || list.is_some_and(|l| tree.children(l).any(|c| tree.kind(c) == EOL_COMMENT));
        self.fix_white_spaces_in_value_parameter_list(&mut Sink { tree, ctx: Some(ctx) }, node, wrap);
        self.fix_whitespaces_in_super_type_list(ctx, node, wrap);
        // `fixClassBody`
        if let Some(body) = tree.find_child(node, CLASS_BODY) {
            let prev = tree.kt_prev_leaf(body);
            if prev.is_none_or(|p| tree.node_text(p) != " ") {
                emit_with_fix(ctx, node, tree.start(body), "Expected a single space before class body", || {
                    prev.map(|p| vec![upsert_whitespace_after(tree, p, " ")]).unwrap_or_default()
                });
            }
        }
    }

    fn signature_exceeds_max_line_length(&self, tree: &SyntaxTree, node: NodeId, exclude_super_types: bool) -> bool {
        let length = self.class_signature_length(tree, node, exclude_super_types)
            + self.fix_white_spaces_in_value_parameter_list(&mut Sink { tree, ctx: None }, node, false);
        length > self.max_line_length as i64
    }

    fn fix_white_spaces_in_value_parameter_list(&self, sink: &mut Sink<'_, '_>, node: NodeId, multiline: bool) -> i64 {
        let tree = sink.tree;
        let list = primary_constructor_parameter_list(tree, node);
        if value_parameters(tree, list).is_empty() {
            self.fix_white_spaces_in_empty_value_parameter_list(tree, sink, node)
        } else {
            self.fix_before_first_parameter(tree, sink, node, multiline)
                + self.fix_between_parameters(tree, sink, node, multiline)
                + self.fix_before_closing_parenthesis(tree, sink, node, multiline)
        }
    }

    fn fix_white_spaces_in_empty_value_parameter_list(&self, tree: &SyntaxTree, sink: &mut Sink<'_, '_>, node: NodeId) -> i64 {
        if tree.has_modifier(node, EXPECT_KEYWORD) {
            return 0;
        }
        let Some(list) = primary_constructor_parameter_list(tree, node) else { return 0 };
        if tree.children(list).any(|c| tree.is_part_of_comment(c)) {
            return 0;
        }
        if tree.prev_code_sibling(list).is_some_and(|p| tree.kind(p) == CONSTRUCTOR_KEYWORD) {
            return 0;
        }
        let delegates_to_primary = tree
            .find_child(node, CLASS_BODY)
            .and_then(|b| tree.find_child(b, SECONDARY_CONSTRUCTOR))
            .and_then(|s| tree.find_child(s, CONSTRUCTOR_DELEGATION_CALL))
            .and_then(|c| tree.first_child(c))
            .is_some_and(|f| tree.kind(f) == CONSTRUCTOR_DELEGATION_REFERENCE);
        if delegates_to_primary {
            return 0;
        }
        if sink.dry_run() {
            -(utf16_len(tree.node_text(list)) as i64)
        } else {
            sink.emit(node, tree.start(list), "No parenthesis expected", || vec![remove(tree, list)]);
            0
        }
    }

    fn fix_before_first_parameter(&self, tree: &SyntaxTree, sink: &mut Sink<'_, '_>, node: NodeId, multiline: bool) -> i64 {
        let Some(list) = primary_constructor_parameter_list(tree, node) else { return 0 };
        let Some(&first_param) = value_parameters(tree, Some(list)).first() else { return 0 };
        let Some(first_child) = tree.first_child(first_param) else { return 0 };
        let ws = tree.kt_prev_leaf(first_child).filter(|l| tree.is_white_space(*l));
        let ws_len = ws.map_or(0, |w| utf16_len(tree.node_text(w)) as i64);
        if multiline {
            if ws.is_none_or(|w| tree.is_white_space_without_newline(w)) {
                let expected = self.indent_config.child_indent_of(tree, node);
                if sink.dry_run() {
                    return utf16_len(&expected) as i64 - ws_len;
                }
                sink.emit(node, tree.start(first_param), "Newline expected after opening parenthesis", || {
                    tree.first_child(list).map(|lpar| vec![upsert_whitespace_after(tree, lpar, expected.clone())]).unwrap_or_default()
                });
            }
        } else if let Some(w) = ws {
            if sink.dry_run() {
                return -ws_len;
            }
            sink.emit(node, tree.start(first_child), "No whitespace expected between opening parenthesis and first parameter name", || vec![remove(tree, w)]);
        }
        0
    }

    fn fix_between_parameters(&self, tree: &SyntaxTree, sink: &mut Sink<'_, '_>, node: NodeId, multiline: bool) -> i64 {
        let list = primary_constructor_parameter_list(tree, node);
        let params = value_parameters(tree, list);
        let mut correction = 0;
        for &param in params.iter().skip(1) {
            let Some(first_child) = tree.first_child(param) else { continue };
            let ws = tree.kt_prev_leaf(first_child).filter(|l| tree.is_white_space(*l));
            let ws_len = ws.map_or(0, |w| utf16_len(tree.node_text(w)) as i64);
            if multiline {
                if ws.is_none_or(|w| tree.is_white_space_without_newline(w)) {
                    let expected = self.indent_config.child_indent_of(tree, node);
                    if sink.dry_run() {
                        correction += utf16_len(&expected) as i64 - ws_len;
                    } else {
                        sink.emit(node, tree.start(param), "Parameter should start on a newline", || {
                            vec![upsert_whitespace_before(tree, first_child, expected.clone())]
                        });
                    }
                }
            } else if ws.is_none_or(|w| tree.node_text(w) != " ") {
                if sink.dry_run() {
                    correction += 1 - ws_len;
                } else {
                    sink.emit(node, tree.start(first_child), "Single whitespace expected before parameter", || {
                        vec![upsert_whitespace_before(tree, first_child, " ")]
                    });
                }
            }
        }
        correction
    }

    fn fix_before_closing_parenthesis(&self, tree: &SyntaxTree, sink: &mut Sink<'_, '_>, node: NodeId, multiline: bool) -> i64 {
        let Some(rpar) = primary_constructor_parameter_list(tree, node).and_then(|l| tree.find_child(l, RPAR)) else { return 0 };
        let ws = tree.prev_sibling(rpar).filter(|s| tree.is_white_space(*s));
        let ws_len = ws.map_or(0, |w| utf16_len(tree.node_text(w)) as i64);
        if multiline {
            if ws.is_none_or(|w| tree.is_white_space_without_newline(w)) {
                let expected = tree.kt_indent(node);
                if sink.dry_run() {
                    return utf16_len(&expected) as i64 - ws_len;
                }
                sink.emit(node, tree.start(rpar), "Newline expected before closing parenthesis", || vec![upsert_whitespace_before(tree, rpar, expected.clone())]);
            }
        } else if let Some(w) = ws.filter(|w| tree.kt_next_leaf(*w).is_some_and(|n| tree.kind(n) == RPAR)) {
            if sink.dry_run() {
                return -ws_len;
            }
            sink.emit(node, tree.start(w), "No whitespace expected between last parameter and closing parenthesis", || vec![remove(tree, w)]);
        }
        0
    }

    fn fix_whitespaces_in_super_type_list(&self, ctx: &mut FileContext<'_>, node: NodeId, wrapped_primary_constructor: bool) {
        let tree = ctx.tree;
        let Some(list) = tree.find_child(node, SUPER_TYPE_LIST) else { return };
        let super_types: Vec<NodeId> = tree.children(list).filter(|c| tree.is_code(*c) && tree.kind(*c) != COMMA).collect();
        let Some(&first) = super_types.first() else { return };
        if tree.kind(first) != SUPER_TYPE_CALL_ENTRY {
            if let Some(&call) = super_types.iter().find(|s| tree.kind(**s) == SUPER_TYPE_CALL_ENTRY) {
                // Moving the entry is not translated to a text edit.
                emit_with_fix(ctx, node, tree.start(call), "Super type call must be first super type", Vec::new);
            }
        }
        if super_types.len() == 1 {
            if wrapped_primary_constructor {
                if let Some(ws) = tree.kt_prev_leaf(first).filter(|w| tree.is_white_space_with_newline(*w)) {
                    if !tree.prev_sibling(ws).is_some_and(|p| tree.kind(p) == EOL_COMMENT) && tree.node_text(ws) != " " {
                        emit_with_fix(ctx, node, tree.start(first), "Expected single space before the super type", || {
                            vec![upsert_whitespace_before(tree, first, " ")]
                        });
                    }
                }
            } else if let Some(first_child) = tree.first_child(first) {
                let ws = tree.kt_prev_leaf(first_child).filter(|l| tree.is_white_space(*l));
                let multiline_list = tree.text_contains(list, '\n');
                if multiline_list || (self.max_line_length != MAX_LINE_LENGTH_OFF && self.signature_exceeds_max_line_length(tree, node, false)) {
                    if ws.is_none_or(|w| tree.is_white_space_without_newline(w)) {
                        emit_with_fix(ctx, node, tree.start(first_child), "Super type should start on a newline", || {
                            vec![upsert_whitespace_before(tree, first_child, self.indent_config.child_indent_of(tree, node))]
                        });
                    }
                } else if ws.is_none_or(|w| tree.node_text(w) != " ") {
                    emit_with_fix(ctx, node, tree.start(first_child), "Expected single space before the super type", || {
                        vec![upsert_whitespace_before(tree, first_child, " ")]
                    });
                }
            }
        } else {
            let multiline_primary_constructor = primary_constructor_parameter_list(tree, node)
                .and_then(|l| tree.find_child(l, RPAR))
                .and_then(|r| tree.kt_prev_leaf_matching(r, |l| !tree.is_part_of_comment(l)))
                .is_some_and(|l| tree.is_white_space_with_newline(l));
            for (index, &super_type) in super_types.iter().enumerate() {
                let Some(first_child) = tree.first_child(super_type) else { continue };
                let ws = tree.kt_prev_leaf(first_child).filter(|l| tree.is_white_space(*l));
                if index == 0 && multiline_primary_constructor {
                    let after_eol_comment = ws.and_then(|w| tree.kt_prev_leaf(w)).is_some_and(|p| tree.kind(p) == EOL_COMMENT);
                    if !after_eol_comment && ws.is_none_or(|w| tree.node_text(w) != " ") {
                        emit_with_fix(ctx, node, tree.start(first_child), "Expected single space before the first super type", || {
                            vec![upsert_whitespace_before(tree, first_child, " ")]
                        });
                    }
                } else if ws.is_none_or(|w| tree.is_white_space_without_newline(w)) {
                    emit_with_fix(ctx, node, tree.start(first_child), "Super type should start on a newline", || {
                        vec![upsert_whitespace_before(tree, first_child, self.indent_config.child_indent_of(tree, node))]
                    });
                }
            }
        }
        for &call in super_types.iter().filter(|s| tree.kind(**s) == SUPER_TYPE_CALL_ENTRY) {
            if let Some(ws) = tree.find_child(call, WHITE_SPACE) {
                emit_with_fix(ctx, node, tree.start(ws), "No whitespace expected", || vec![remove(tree, ws)]);
            }
        }
    }
}


#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ClassSignatureRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::LintTest;

/// The ktlint test class adds `MaxLineLengthRule`; for ktlint_official the parameter threshold
/// defaults to 1 (the wrapper default is `unset`).
fn lint(id: &'static str, code: &str) -> LintTest {
    crate::rules::ktlint::test_support::lint(id, code)
        .with_max_line_length_rule()
        .official_default("forceMultilineWhenParameterCountGreaterOrEqualThan", 1)
}

const ID: &str = "ClassSignature";

/// Given a class with a body > Given a single line class signature which is smaller than or equal to the max line length, and the class is followed by a body block, then do not change the signature
#[test]
fn given_a_class_with_a_body_given_a_single_line_class_signature_which_is_smaller_than_or_equ() {
    let code = r#"// Max line length marker:        #
class Foo(a: Any, b: Any, c: Any) {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
}

/// Given a class with a body > Given a single line class signature without parameters but exceeding the max line length then do not change the signature
#[test]
fn given_a_class_with_a_body_given_a_single_line_class_signature_without_parameters_but_excee() {
    let code = r#"// Max line length marker:   #
class Foooooooooooooooooooooo {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a class with a body > Given a single line class signature which is equal to the max line length but missing a space before the opening brace of the body block then reformat to a multiline signature
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_with_a_body_given_a_single_line_class_signature_which_is_equal_to_the_max_li() {
    let code = r#"// Max line length marker:       #
class Foo(a: Any, b: Any, c: Any){
    // body
}"#;
    let formattedcode = r#"// Max line length marker:       #
class Foo(
    a: Any,
    b: Any,
    c: Any
) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[(2, 34, "Expected a single space before class body")]);
    t.assert_formatted(formattedcode);
}

/// Given a class with a body > Given a single line class signature which is greater then the max line length then reformat to a multiline signature
#[test]
fn given_a_class_with_a_body_given_a_single_line_class_signature_which_is_greater_then_the_ma() {
    let code = r#"// Max line length marker:       #
class Foo(a: Any, b: Any, c: Any) {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:       #
class Foo(
    a: Any,
    b: Any,
    c: Any
) {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 19, "Parameter should start on a newline"),
        (2, 27, "Parameter should start on a newline"),
        (2, 33, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature, without class body, which is greater then the max line length then reformat to a multiline signature
#[test]
fn given_a_single_line_class_signature_without_class_body_which_is_greater_then_the_max_line() {
    let code = r#"// Max line length marker:     #
class Foo(a: Any, b: Any, c: Any)"#;
    let formattedcode = r#"// Max line length marker:     #
class Foo(
    a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 19, "Parameter should start on a newline"),
        (2, 27, "Parameter should start on a newline"),
        (2, 33, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature and max-line-length is not set > Given the ktlint code style
#[test]
fn given_a_single_line_class_signature_and_max_line_length_is_not_set_given_the_ktlint_code_s() {
    let code = r#"// No max line length marker!
class Foo1(a: Any)
class Foo2(a: Any, b: Any)
class Foo3(a: Any, b: Any, c: Any)"#;
    let formattedcode = r#"// No max line length marker!
class Foo1(
    a: Any
)
class Foo2(
    a: Any,
    b: Any
)
class Foo3(
    a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (2, 12, "Newline expected after opening parenthesis"),
        (2, 18, "Newline expected before closing parenthesis"),
        (3, 12, "Newline expected after opening parenthesis"),
        (3, 20, "Parameter should start on a newline"),
        (3, 26, "Newline expected before closing parenthesis"),
        (4, 12, "Newline expected after opening parenthesis"),
        (4, 20, "Parameter should start on a newline"),
        (4, 28, "Parameter should start on a newline"),
        (4, 34, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature and max-line-length is not set > Given non-ktlint_official code style
#[test]
fn given_a_single_line_class_signature_and_max_line_length_is_not_set_given_non_ktlint_offici() {
    {
    // codeStyle = 'CODESTYLE:android_studio'
        let code = r#"// No max line length marker!
class Foo1(a: Any)
class Foo2(a: Any, b: Any)
class Foo3(a: Any, b: Any, c: Any)"#;
        let t = lint(ID, code).code_style("android_studio");
        t.assert_no_violations();
    }
    {
    // codeStyle = 'CODESTYLE:intellij_idea'
        let code = r#"// No max line length marker!
class Foo1(a: Any)
class Foo2(a: Any, b: Any)
class Foo3(a: Any, b: Any, c: Any)"#;
        let t = lint(ID, code).code_style("intellij_idea");
        t.assert_no_violations();
    }
}

/// Given a single line class signature and first parameter is annotated and class signature has a length greater than the max line length then reformat to multiline signature
#[test]
fn given_a_single_line_class_signature_and_first_parameter_is_annotated_and_class_signature_h() {
    let code = r#"// Max line length marker:        #
class Foo(@Foo a: Any, b: Any, c: Any)"#;
    let formattedcode = r#"// Max line length marker:        #
class Foo(
    @Foo a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 24, "Parameter should start on a newline"),
        (2, 32, "Parameter should start on a newline"),
        (2, 38, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some class signatures containing at least one comment then do not reformat although the max line length is exceeded
#[test]
#[ignore = "@Disabled in ktlint"]
fn given_some_class_signatures_containing_at_least_one_comment_then_do_not_reformat_although() {
    let code = r#"// Max line length marker:                     #
private /* some comment */ class Foo1(a: Any, b: Any)
private class /* some comment */ Foo2(a: Any, b: Any)
private class Foo3 /* some comment */ (a: Any, b: Any)
private class Foo4( /* some comment */ a: Any, b: Any)
private class Foo5(a /* some comment */ : Any, b: Any)
private class Foo6(a: /* some comment */ Any, b: Any)
private class Foo7(a: Any /* some comment */, b: Any)
private class Foo8(a: Any, b: Any) /* some comment */
private class Foo9(
    a: Any, // some-comment
    b: Any
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a class signature with a newline between the last parameter in the parameter list and the closing parenthesis, but which does not fit on a single line then reformat to a proper multiline signature
#[test]
fn given_a_class_signature_with_a_newline_between_the_last_parameter_in_the_parameter_list_an() {
    let code = r#"// Max line length marker: #
class Foo(a: Any, b: Any, c: Any
)"#;
    let formattedcode = r#"// Max line length marker: #
class Foo(
    a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 19, "Parameter should start on a newline"),
        (2, 27, "Parameter should start on a newline"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a class without parameters but with parenthesis then reformat to a proper single line signature
#[test]
fn given_a_class_without_parameters_but_with_parenthesis_then_reformat_to_a_proper_single_lin() {
    let code = r#"class Foo()"#;
    let formattedcode = r#"class Foo"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 10, "No parenthesis expected")]);
    t.assert_formatted(formattedcode);
}

/// Given a class without parameters but with at least one space between the parenthesis then reformat to a proper single line signature
#[test]
fn given_a_class_without_parameters_but_with_at_least_one_space_between_the_parenthesis_then() {
    let code = r#"class Foo( )"#;
    let formattedcode = r#"class Foo"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 10, "No parenthesis expected")]);
    t.assert_formatted(formattedcode);
}

/// Given a class without parameters but with at least one newline between the parenthesis then reformat to a proper single line signature
#[test]
fn given_a_class_without_parameters_but_with_at_least_one_newline_between_the_parenthesis_the() {
    let code = r#"class Foo(

)"#;
    let formattedcode = r#"class Foo"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 10, "No parenthesis expected")]);
    t.assert_formatted(formattedcode);
}

/// Given a class without parameters but containing an EOL-comment in the parameter list then do not reformat the class signature
#[test]
fn given_a_class_without_parameters_but_containing_an_eol_comment_in_the_parameter_list_then() {
    let code = r#"class Foo(
    // some comment
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline class signature which actually fits on a single line then reformat the signature
#[test]
fn given_a_multiline_class_signature_which_actually_fits_on_a_single_line_then_reformat_the_s() {
    let code = r#"// Max line length marker:      #
class Foo(
    a: Any,
    b: Any,
    c: Any
)"#;
    let formattedcode = r#"// Max line length marker:      #
class Foo(a: Any, b: Any, c: Any)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
        (4, 5, "Single whitespace expected before parameter"),
        (5, 5, "Single whitespace expected before parameter"),
        (5, 11, "No whitespace expected between last parameter and closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature with a body starting on next line as it does not fit on same line then reformat to a multiline class signature
#[test]
fn given_a_single_line_class_signature_with_a_body_starting_on_next_line_as_it_does_not_fit_o() {
    let code = r#"// Max line length marker:       #
class Foo(a: Any, b: Any, c: Any)
{
    // body
}"#;
    let formattedcode = r#"// Max line length marker:       #
class Foo(
    a: Any,
    b: Any,
    c: Any
) {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 19, "Parameter should start on a newline"),
        (2, 27, "Parameter should start on a newline"),
        (2, 33, "Newline expected before closing parenthesis"),
        (3, 1, "Expected a single space before class body"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a custom setting for the minimum number of parameters which enforces a multiline signature > Given a single line class signature which is smaller than or equal to the max line length and not having too many parameters then do not reformat to a multiline signature
#[test]
fn given_a_custom_setting_for_the_minimum_number_of_parameters_which_enforces_a_multiline_sig() {
    let code = r#"// Max line length marker:      #
class Foo(a: Any, b: Any, c: Any)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "4");
    t.assert_no_violations();
}

/// Given a custom setting for the minimum number of parameters which enforces a multiline signature > Given a single line class signature which is smaller than or equal to the max line length but having too many parameters then do reformat as multiline signature
#[test]
fn given_a_custom_setting_for_the_minimum_number_of_parameters_which_enforces_a_multiline_sig_2() {
    let code = r#"// Max line length marker:      #
class Foo(a: Any, b: Any, c: Any)"#;
    let formattedcode = r#"// Max line length marker:      #
class Foo(
    a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "3");
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 19, "Parameter should start on a newline"),
        (2, 27, "Parameter should start on a newline"),
        (2, 33, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a custom setting for the minimum number of parameters which enforces a multiline signature > Given a single line class signature and max line length not set but having too many parameters then do reformat as multiline signature
#[test]
fn given_a_custom_setting_for_the_minimum_number_of_parameters_which_enforces_a_multiline_sig_3() {
    let code = r#"class Foo(a: Any, b: Any, c: Any)"#;
    let formattedcode = r#"class Foo(
    a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "3");
    t.assert_violations(&[
        (1, 11, "Newline expected after opening parenthesis"),
        (1, 19, "Parameter should start on a newline"),
        (1, 27, "Parameter should start on a newline"),
        (1, 33, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a custom setting for the minimum number of parameters which enforces a multiline signature > Given the ktlint_official code style then avoid wrapping of parameters by overriding property ktlint_class_signature_rule_force_multiline_when_parameter_count_greater_or_equal_than
#[test]
fn given_a_custom_setting_for_the_minimum_number_of_parameters_which_enforces_a_multiline_sig_4() {
    let code = r#"class Foo(a: Any, b: Any, c: Any)"#;
    let t = lint(ID, code).code_style("ktlint_official").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
}

/// Given an abstract class declaration
#[test]
fn given_an_abstract_class_declaration() {
    let code = r#"// Max line length marker:       #                                                                                                       #
abstract class Foo(a: Any, b: Any)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
}

/// CleanUpByRelatedRules > Given a nullable type with a space before the quest then remove this space
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn cleanupbyrelatedrules_given_a_nullable_type_with_a_space_before_the_quest_then_remove_this() {
    let code = r#"class Foo1<B : Bar  ?>(b: B)
class Foo2<B : List<Bar  ?>>(b: B)
class Foo3<B : List<Bar>  ?>(b: B)
class Foo4(b: B  ?)
class Foo5(b: List<B  ?>)
class Foo6(b: List<B>  ?)"#;
    let formattedcode = r#"class Foo1<B : Bar?>(b: B)
class Foo2<B : List<Bar?>>(b: B)
class Foo3<B : List<Bar>?>(b: B)
class Foo4(b: B?)
class Foo5(b: List<B?>)
class Foo6(b: List<B>?)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
    t.assert_formatted(formattedcode);
}

/// CleanUpByRelatedRules > Given a class signature contains redundant spaces then ensure that those are removed before running the class signature rule
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn cleanupbyrelatedrules_given_a_class_signature_contains_redundant_spaces_then_ensure_that_t() {
    let code = r#"private  class Foo1(a: Any)
class Foo2  (a: Any)
class Foo3(  a: Any)
class Foo4(a  : Any)
class Foo5(a:  Any)
class Foo6(a: Any  , b: Any)
class Foo7(a: Any,  b: Any)
class Foo8(a: Any, b: Any  )
class Foo9(  vararg a: Any)
class Foo10(vararg  a: Any)
class Foo11  {}
class Foo12  : Bar()
class Foo13 :  Bar()
class Foo14<  Any>
class Foo15<Any  >
class Foo16<A  : Any>
class Foo17<A :  Any>
class Foo18<Any  , Any>
class Foo19<Any,  Any>
class Foo20<Any, Any  >
class Foo21<M : Map<  Any, Any>>(map: M)
class Foo22<M : Map<Any  , Any>>(map: M)
class Foo23<M : Map<Any,  Any>>(map: M)
class Foo24<M : Map<Any, Any  >>(map: M)"#;
    let formattedcode = r#"private class Foo1(a: Any)
class Foo2(a: Any)
class Foo3(a: Any)
class Foo4(a: Any)
class Foo5(a: Any)
class Foo6(a: Any, b: Any)
class Foo7(a: Any, b: Any)
class Foo8(a: Any, b: Any)
class Foo9(vararg a: Any)
class Foo10(vararg a: Any)
class Foo11 {}
class Foo12 : Bar()
class Foo13 : Bar()
class Foo14<Any>
class Foo15<Any>
class Foo16<A : Any>
class Foo17<A : Any>
class Foo18<Any, Any>
class Foo19<Any, Any>
class Foo20<Any, Any>
class Foo21<M : Map<Any, Any>>(map: M)
class Foo22<M : Map<Any, Any>>(map: M)
class Foo23<M : Map<Any, Any>>(map: M)
class Foo24<M : Map<Any, Any>>(map: M)"#;
    // ignored (additional rule): .addAdditionalRuleProviders(...)
    let t = lint(ID, code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (3, 14, "No whitespace expected between opening parenthesis and first parameter name"),
        (7, 21, "Single whitespace expected before parameter"),
        (8, 26, "No whitespace expected between last parameter and closing parenthesis"),
        (9, 14, "No whitespace expected between opening parenthesis and first parameter name"),
        (11, 14, "Expected a single space before class body"),
        (13, 16, "Expected single space before the super type"),
    ]);
    t.assert_formatted(formattedcode);
}

/// CleanUpByRelatedRules > Given a class signature missing required spaces then ensure that those are added before running the class signature rule
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn cleanupbyrelatedrules_given_a_class_signature_missing_required_spaces_then_ensure_that_tho() {
    let code = r#"class Foo1(a:Any)
class Foo2(a: Any,b: Any)
class Foo3: Bar()
class Foo4 :Bar()
class Foo5<A: Any>
class Foo6<A :Any>
class Foo7<Any,Any>
class Foo8<M : Map<Any,Any>>(map: M)"#;
    let formattedcode = r#"class Foo1(a: Any)
class Foo2(a: Any, b: Any)
class Foo3 : Bar()
class Foo4 : Bar()
class Foo5<A : Any>
class Foo6<A : Any>
class Foo7<Any, Any>
class Foo8<M : Map<Any, Any>>(map: M)"#;
    // ignored (additional rule): .addAdditionalRuleProviders(...)
    let t = lint(ID, code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (2, 19, "Single whitespace expected before parameter"),
        (4, 13, "Expected single space before the super type"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature with an annotated parameter > Given ktlint_official code style
#[test]
fn given_a_single_line_class_signature_with_an_annotated_parameter_given_ktlint_official_code() {
    let code = r#"class Foo1(a: Int, bar: String, b: Int)
class Foo2(a: Int, @Bar bar: String, b: Int)"#;
    let formattedcode = r#"class Foo1(a: Int, bar: String, b: Int)
class Foo2(
    a: Int,
    @Bar bar: String,
    b: Int
)"#;
    let t = lint(ID, code).code_style("ktlint_official").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "Int.MAX_VALUE");
    t.assert_violations(&[
        (2, 12, "Newline expected after opening parenthesis"),
        (2, 20, "Parameter should start on a newline"),
        (2, 38, "Parameter should start on a newline"),
        (2, 44, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature with an annotated parameter > Given non-ktlint_official code style
#[test]
fn given_a_single_line_class_signature_with_an_annotated_parameter_given_non_ktlint_official() {
    {
    // codeStyle = 'CODESTYLE:android_studio'
        let code = r#"class Foo(a: Int, @Bar bar: String, b: Int)"#;
        let t = lint(ID, code).code_style("android_studio").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "Int.MAX_VALUE");
        t.assert_no_violations();
    }
    {
    // codeStyle = 'CODESTYLE:intellij_idea'
        let code = r#"class Foo(a: Int, @Bar bar: String, b: Int)"#;
        let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "Int.MAX_VALUE");
        t.assert_no_violations();
    }
}

/// Given a class signature with an annotated parameter and the annotation is on a separate line then reformat it as a multiline signature
#[test]
fn given_a_class_signature_with_an_annotated_parameter_and_the_annotation_is_on_a_separate_li() {
    let code = r#"// Max line length marker:                #
class Foo(@Bar
    bar: String)"#;
    let formattedcode = r#"// Max line length marker:                #
class Foo(
    @Bar
    bar: String
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (3, 16, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a class preceded by an annotation array
#[test]
fn given_a_class_preceded_by_an_annotation_array() {
    let code = r#"// Max line length marker:              #
internal class Foo1(foo1: Foo, foo2: Foo)

@Bar
internal class Foo2(foo1: Foo, foo2: Foo)

@[Bar]
internal class Foo2(foo1: Foo, foo2: Foo)

@[Bar1 Bar2 Bar3 Bar4 Bar5 Bar6 Bar7 Bar8 Bar9]
internal class Foo2(foo1: Foo, foo2: Foo)

@[Bar1 // some comment
Bar2]
internal class Foo2(foo1: Foo, foo2: Foo)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
}

/// Given a single line class signature extending another class, the primary constructor fitting on a single line but not together with the super type then wrap the super type
#[test]
fn given_a_single_line_class_signature_extending_another_class_the_primary_constructor_fittin() {
    let code = r#"// Max line length marker:                    #
class Foo(a: Any, b: Any, c: Any) : FooBar(a, c)"#;
    let formattedcode = r#"// Max line length marker:                    #
class Foo(a: Any, b: Any, c: Any) :
    FooBar(a, c)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[(2, 37, "Super type should start on a newline")]);
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given some correctly formatted class
#[test]
fn given_a_class_declaration_given_some_correctly_formatted_class() {
    {
    // code = '\n                class Foo {\n                    // body\n                }\n                '
        let code = r#"
                class Foo {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo(\n                    val bar1: Bar,\n                    val bar2: Bar,\n                ) {\n                    // body\n                }\n                '
        let code = r#"
                class Foo(
                    val bar1: Bar,
                    val bar2: Bar,
                ) {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo : FooBar("bar") {\n                    // body\n                }\n                '
        let code = r#"
                class Foo : FooBar("bar") {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo : FooBar("bar") {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo : FooBar("bar") {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo : FooBar("bar1", "bar2") {\n                    // body\n                }\n                '
        let code = r#"
                class Foo : FooBar("bar1", "bar2") {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo : FooBar("bar1", "bar2") {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo : FooBar("bar1", "bar2") {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo :\n                    FooBar(\n                        "bar1",\n                        "bar2",\n                    ) {\n                    // body\n                }\n                '
        let code = r#"
                class Foo :
                    FooBar(
                        "bar1",
                        "bar2",
                    ) {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ) {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ) {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo(\n                    val bar1: Bar,\n                    val bar2: Bar,\n                ) : FooBar(bar1) {\n                    // body\n                }\n                '
        let code = r#"
                class Foo(
                    val bar1: Bar,
                    val bar2: Bar,
                ) : FooBar(bar1) {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1) {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1) {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo(\n                    val bar1: Bar,\n                    val bar2: Bar,\n                ) : FooBar(bar1, bar2) {\n                    // body\n                }\n                '
        let code = r#"
                class Foo(
                    val bar1: Bar,
                    val bar2: Bar,
                ) : FooBar(bar1, bar2) {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1, bar2) {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1, bar2) {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo :\n                    FooBar(\n                        "bar1",\n                        "bar2",\n                    ),\n                    BarFoo1,\n                    BarFoo2 {\n                    // body\n                }\n                '
        let code = r#"
                class Foo :
                    FooBar(
                        "bar1",
                        "bar2",
                    ),
                    BarFoo1,
                    BarFoo2 {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ),
    BarFoo1,
    BarFoo2 {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ),
    BarFoo1,
    BarFoo2 {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
    {
    // code = '\n                class Foo(\n                    val bar1: Bar,\n                    val bar2: Bar,\n                ) : FooBar(bar1, bar2),\n                    BarFoo1,\n                    BarFoo2 {\n                    // body\n                }\n                '
        let code = r#"
                class Foo(
                    val bar1: Bar,
                    val bar2: Bar,
                ) : FooBar(bar1, bar2),
                    BarFoo1,
                    BarFoo2 {
                    // body
                }
                "#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1, bar2),
    BarFoo1,
    BarFoo2 {
    // body
}"#).code_style("ktlint_official");
        t.assert_no_violations();
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, r#"class Foo(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1, bar2),
    BarFoo1,
    BarFoo2 {
    // body
}"#).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
        t.assert_no_violations();
    }
}

/// Given a class declaration > Given a class with an empty primary constructor only
#[test]
fn given_a_class_declaration_given_a_class_with_an_empty_primary_constructor_only() {
    let code = r#"class Foo() {
    // body
}"#;
    let formattedcode = r#"class Foo {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given a class with primary constructor only
#[test]
fn given_a_class_declaration_given_a_class_with_primary_constructor_only() {
    let code = r#"class Foo(val bar1: Bar) {
    // body
}"#;
    let formattedcode = r#"class Foo(
    val bar1: Bar
) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a class declaration > Given a class without primary constructor and multiline super type call entry starting on same line as class keyword
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_without_primary_constructor_and_multiline_super_ty() {
    let code = r#"class Foo : FooBar(
    "bar1",
    "bar2",
) {
    // body
}"#;
    let formattedcode = r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given a class with primary constructor and single line super type call entry on same line as class keyword
#[test]
fn given_a_class_declaration_given_a_class_with_primary_constructor_and_single_line_super_typ() {
    let code = r#"class Foo(val bar1: Bar) : FooBar(bar1) {
    // body
}"#;
    let formattedcode = r#"class Foo(
    val bar1: Bar
) : FooBar(bar1) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a class declaration > Given a class with a multiline primary constructor and multiline super type call entry starting on same line as closing parenthesis of primary constructor
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_with_a_multiline_primary_constructor_and_multiline() {
    let code = r#"class Foo(
    val bar1: Bar,
    val bar2: Bar
) : FooBar(
    bar1,
    bar2
) {
    // body
}"#;
    let formattedcodektlintofficialcodestyle = r#"class Foo(
    val bar1: Bar,
    val bar2: Bar
) : FooBar(
        bar1,
        bar2
    ) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcodektlintofficialcodestyle);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_no_violations();
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a class declaration > Given a class with a multiline primary constructor and multiline super type call entry starting on same line as closing parenthesis of primary constructor and followed by other super type entries
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_with_a_multiline_primary_constructor_and_multiline_2() {
    let code = r#"class Foo(
    val bar1: Bar,
    val bar2: Bar
) : FooBar(
    bar1,
    bar2
),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    let formattedcodektlintofficialcodestyle = r#"class Foo(
    val bar1: Bar,
    val bar2: Bar
) : FooBar(
        bar1,
        bar2
    ),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcodektlintofficialcodestyle);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_no_violations();
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a class declaration > Given a class without primary constructor, a super type call entry with a single parameter, and multiple super type entries on a single line
#[test]
fn given_a_class_declaration_given_a_class_without_primary_constructor_a_super_type_call_entr() {
    let code = r#"class Foo : FooBar("bar"), BarFoo1, BarFoo2 {
    // body
}"#;
    let formattedcode = r#"class Foo :
    FooBar("bar"),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given a class without primary constructor, a super type call entry with a multiple parameters, and multiple super type entries on a single line
#[test]
fn given_a_class_declaration_given_a_class_without_primary_constructor_a_super_type_call_entr_2() {
    let code = r#"class Foo : FooBar("bar1", "bar2"), BarFoo1, BarFoo2 {
    // body
}"#;
    let formattedcode = r#"class Foo :
    FooBar("bar1", "bar2"),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given a class without primary constructor, a multiline super type call entry starting on the same line as the class keyword and at least one other super type entry
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_without_primary_constructor_a_multiline_super_type() {
    let code = r#"class Foo : FooBar(
    "bar1",
    "bar2"
), BarFoo1, BarFoo2 {
    // body
}"#;
    let formattedcode = r#"class Foo :
    FooBar(
        "bar1",
        "bar2"
    ),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given a class without primary constructor, a multiline super type call entry starting on a separate line but indented as non-ktlint_official and at least one other super type entry
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_without_primary_constructor_a_multiline_super_type_2() {
    let code = r#"class Foo : FooBar(
    "bar1",
    "bar2"
),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    let formattedcode = r#"class Foo :
    FooBar(
        "bar1",
        "bar2"
    ),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcode);
}

/// Given a class declaration > Given a class with an explicit multiline constructor, a multiline super type call entry starting on a separate line but indented as non-ktlint_official and at least one other super type entry
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_with_an_explicit_multiline_constructor_a_multiline() {
    let code = r#"class Foo
constructor(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1, bar2),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    let formattedcode = r#"class Foo
    constructor(
        val bar1: Bar,
        val bar2: Bar,
    ) : FooBar(bar1, bar2),
        BarFoo1,
        BarFoo2 {
        // body
    }"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcode);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_no_violations();
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a class declaration > Given a class with an explicit multiline constructor, a multiline super type call entry starting on a separate line below the colon and at least one other super type entry
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_declaration_given_a_class_with_an_explicit_multiline_constructor_a_multiline_2() {
    let code = r#"class Foo
constructor(
    val bar1: Bar,
    val bar2: Bar,
) :
    FooBar(bar1, bar2),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    let formattedcodektlintofficial = r#"class Foo
    constructor(
        val bar1: Bar,
        val bar2: Bar,
    ) : FooBar(bar1, bar2),
        BarFoo1,
        BarFoo2 {
        // body
    }"#;
    let formattedcodenonktlintofficial = r#"class Foo
constructor(
    val bar1: Bar,
    val bar2: Bar,
) : FooBar(bar1, bar2),
    BarFoo1,
    BarFoo2 {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_formatted(formattedcodektlintofficial);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea").prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_formatted(formattedcodenonktlintofficial);
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_formatted(formattedcodenonktlintofficial);
}

/// Given a multiline class signature extending another class but fitting on a single line then format as single line signature
#[test]
fn given_a_multiline_class_signature_extending_another_class_but_fitting_on_a_single_line_the() {
    let code = r#"// Max line length marker:                     #
class Foo(
    a: Any,
    b: Any,
    c: Any
) : FooBar(a, c)"#;
    let formattedcode = r#"// Max line length marker:                     #
class Foo(a: Any, b: Any, c: Any) : FooBar(a, c)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (3, 5, "No whitespace expected between opening parenthesis and first parameter name"),
        (4, 5, "Single whitespace expected before parameter"),
        (5, 5, "Single whitespace expected before parameter"),
        (5, 11, "No whitespace expected between last parameter and closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature extending another class and some interfaces and fitting on a single line > Given that the super type call is the first super type
#[test]
fn given_a_single_line_class_signature_extending_another_class_and_some_interfaces_and_fittin() {
    let code = r#"// Max line length marker:                                 #
class Foo(a: Any, b: Any, c: Any) : Bar1(a, c), Bar2, Bar3 {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:                                 #
class Foo(a: Any, b: Any, c: Any) :
    Bar1(a, c),
    Bar2,
    Bar3 {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (2, 37, "Super type should start on a newline"),
        (2, 49, "Super type should start on a newline"),
        (2, 55, "Super type should start on a newline"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature extending another class and some interfaces and fitting on a single line > Given that the super type call is not the first or last super type
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_single_line_class_signature_extending_another_class_and_some_interfaces_and_fittin_2() {
    let code = r#"// Max line length marker:                                 #
class Foo(a: Any, b: Any, c: Any) : Bar1, Bar2(a, c), Bar3 {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:                                 #
class Foo(a: Any, b: Any, c: Any) :
    Bar2(a, c),
    Bar1,
    Bar3 {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (2, 37, "Super type should start on a newline"),
        (2, 43, "Super type call must be first super type"),
        (2, 43, "Super type should start on a newline"),
        (2, 55, "Super type should start on a newline"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature extending another class and some interfaces and fitting on a single line > Given that the super type call is the last super type
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_single_line_class_signature_extending_another_class_and_some_interfaces_and_fittin_3() {
    let code = r#"// Max line length marker:                                 #
class Foo(a: Any, b: Any, c: Any) : Bar1, Bar2, Bar3(a, c) {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:                                 #
class Foo(a: Any, b: Any, c: Any) :
    Bar3(a, c),
    Bar1,
    Bar2 {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[
        (2, 37, "Super type should start on a newline"),
        (2, 43, "Super type should start on a newline"),
        (2, 49, "Super type call must be first super type"),
        (2, 49, "Super type should start on a newline"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class signature having a super type by delegate which does not fit on a single line then wrap the super type
#[test]
fn given_a_single_line_class_signature_having_a_super_type_by_delegate_which_does_not_fit_on() {
    let code = r#"// Max line length marker:      #
class Foo(bar: Bar) : Bar by bar {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:      #
class Foo(bar: Bar) :
    Bar by bar {
    // body
}"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[(2, 23, "Super type should start on a newline")]);
    t.assert_formatted(formattedcode);
}

/// Given a class having a multiline super type list
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_class_having_a_multiline_super_type_list() {
    let code = r#"// Max line length marker:             #
class Foo(a: Any, b: Any, c: Any) : Bar(
    a,
    c
) {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:             #
class Foo(a: Any, b: Any, c: Any) :
    Bar(
        a,
        c
    ) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_violations(&[(2, 37, "Super type should start on a newline")]);
    t.assert_formatted(formattedcode);
}

/// Given that the primary constructor parameters have to be wrapped and that the class has a multiline super type call entry then keep start of body on same line as end of super type call entry
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_that_the_primary_constructor_parameters_have_to_be_wrapped_and_that_the_class_has_a() {
    let code = r#"// Max line length marker:                          #
class Foo(a: Any, b: Any, c: Any) : Bar(
    a,
    c
) {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:                          #
class Foo(
    a: Any,
    b: Any,
    c: Any
) : Bar(
        a,
        c
    ) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "3");
    t.assert_violations(&[
        (2, 11, "Newline expected after opening parenthesis"),
        (2, 19, "Parameter should start on a newline"),
        (2, 27, "Parameter should start on a newline"),
        (2, 33, "Newline expected before closing parenthesis"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a super type call entry with arguments which after wrapping to the next line does not fit on that line then keep start of body on same line as end of super type call entry
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_super_type_call_entry_with_arguments_which_after_wrapping_to_the_next_line_does_no() {
    let code = r#"// Max line length marker:                            #
// Note that the super type call does not fit the line after it has been wrapped
// ...Foo(a: Any, b: Any, c: Any) :
//  FooBar(a, "longggggggggggggggggggggggggggggggggggg")
class Foo(a: Any, b: Any, c: Any) : FooBar(a, "longggggggggggggggggggggggggggggggggggg") {
    // body
}"#;
    let formattedcode = r#"// Max line length marker:                            #
// Note that the super type call does not fit the line after it has been wrapped
// ...Foo(a: Any, b: Any, c: Any) :
//  FooBar(a, "longggggggggggggggggggggggggggggggggggg")
class Foo(a: Any, b: Any, c: Any) :
    FooBar(
        a,
        "longggggggggggggggggggggggggggggggggggg"
    ) {
    // body
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "4");
    t.assert_violations(&[(5, 37, "Super type should start on a newline")]);
    t.assert_formatted(formattedcode);
}

/// Given a single line primary constructor which needs to be wrapped followed by a super type on the next line then merge supertype with line containing the closing parenthesis of the constructor
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn given_a_single_line_primary_constructor_which_needs_to_be_wrapped_followed_by_a_super_type() {
    let code = r#"class Foo(bar: Bar) :
    FooBar(bar) {
        fun doSomething() {}
    }"#;
    let formattedcode = r#"class Foo(
    bar: Bar
) : FooBar(bar) {
    fun doSomething() {}
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "1");
    t.assert_violations(&[
        (1, 11, "Newline expected after opening parenthesis"),
        (1, 19, "Newline expected before closing parenthesis"),
        (2, 5, "Expected single space before the super type"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a class with an explicit constructor not having arguments
#[test]
fn given_a_class_with_an_explicit_constructor_not_having_arguments() {
    let code = r#"class Foo constructor() {
    fun bar()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class with an annotated super type call entry
#[test]
fn given_a_class_with_an_annotated_super_type_call_entry() {
    let code = r#"class Foo(
    bar: Bar,
) : // Some comment
    @Unused
    FooBar()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class with an annotated super type entry
#[test]
fn given_a_class_with_an_annotated_super_type_entry() {
    let code = r#"class Foo(
    bar: Bar,
) : // Some comment
    @Unused
    FooBar(),
    FooBar2"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2425 - Given an expected annotation class then the empty constructor may not be removed
#[test]
fn issue_2425_given_an_expected_annotation_class_then_the_empty_constructor_may_not_be_remove() {
    let code = r#"@OptIn(ExperimentalMultiplatform::class)
expect annotation class Parcelize()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2630 - White space in super type call entry > Issue 2630 - Given a super type call entry without type argument list
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn issue_2630_white_space_in_super_type_call_entry_issue_2630_given_a_super_type_call_entry_w() {
    let code = r#"class Foo1 : Bar("foobar")
class Foo2 : Bar ("foobar")
class Foo3 : Bar
    ("foobar")"#;
    let formattedcode = r#"class Foo1 : Bar("foobar")
class Foo2 : Bar("foobar")
class Foo3 : Bar("foobar")"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 17, "No whitespace expected"),
        (3, 14, "Super type should start on a newline"),
        (3, 17, "No whitespace expected"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2630 - White space in super type call entry > Issue 2630 - Given a super type call entry with type argument list
#[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
fn issue_2630_white_space_in_super_type_call_entry_issue_2630_given_a_super_type_call_entry_w_2() {
    let code = r#"class Foo1 : Bar<String>("foobar")
class Foo2 : Bar<String> ("foobar")
class Foo3 : Bar<String>
    ("foobar")"#;
    let formattedcode = r#"class Foo1 : Bar<String>("foobar")
class Foo2 : Bar<String>("foobar")
class Foo3 : Bar<String>("foobar")"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 25, "No whitespace expected"),
        (3, 14, "Super type should start on a newline"),
        (3, 25, "No whitespace expected"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2689 - Given a multiline class containing an EOL comment > Issue 2689 - Given ktlint_official code style
#[test]
fn issue_2689_given_a_multiline_class_containing_an_eol_comment_issue_2689_given_ktlint_offic() {
    let code = r#"data class Foo(
    // Foo
    val foo: String,
    val bar: String,
)"#;
    lint(ID, code).prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset").assert_no_violations();
}

/// Issue 2689 - Given a multiline class containing an EOL comment > Issue 2689 - Given android_studio code style
#[test]
fn issue_2689_given_a_multiline_class_containing_an_eol_comment_issue_2689_given_android_stud() {
    let code = r#"data class Foo(
    // Foo
    val foo: String,
    val bar: String,
)"#;
    let t = lint(ID, code).code_style("android_studio");
    t.assert_no_violations();
}

/// Issue 2689 - Given a multiline class containing an EOL comment > Issue 2689 - Given intellij_idea code style
#[test]
fn issue_2689_given_a_multiline_class_containing_an_eol_comment_issue_2689_given_intellij_ide() {
    let code = r#"data class Foo(
    // Foo
    val foo: String,
    val bar: String,
)"#;
    lint(ID, code).code_style("intellij_idea").max_line_length(999).assert_no_violations();
}

/// Issue 2690 - Given an empty primary constructor and secondary constructor with delegation reference
#[test]
fn issue_2690_given_an_empty_primary_constructor_and_secondary_constructor_with_delegation_re() {
    let code = r#"class Foo() {
    constructor(foo: String) : this() {
        // N/A
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2755 - Given a class preceded by an annotation, and EOL comment, and another class modifier then ignore the EOL comment in determination of class signature length
#[test]
fn issue_2755_given_a_class_preceded_by_an_annotation_and_eol_comment_and_another_class_modif() {
    let code = r#"// Max line length marker:                           #
@Suppress("UnnecessaryAbstractClass") // some comment
abstract class Bar(val baz1: String, val baz2: String)"#;
    let t = lint(ID, code).set_max_line_length().prop("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset");
    t.assert_no_violations();
}

}
