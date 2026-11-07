//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/PropertyWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` / `maxLineLength` properties from detekt-rules-ktlint-wrapper
//! PropertyWrapping.kt (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, max_line_length, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use super::wrapping::offset_before;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PropertyWrapping",
            rule_set: RULE_SET,
            description: "Type or value of properties must wrap if parameters don't fit on a single line",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(PropertyWrapping {
                meta: meta.clone(),
                indent_config: IndentConfig::from_config(config),
                max_line_length: max_line_length(config),
            })
        },
    }
}

struct PropertyWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for PropertyWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(PROPERTY) {
            self.rearrange_property(ctx, node);
        }
    }
}

impl PropertyWrapping {
    fn rearrange_property(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let base_indent_length = utf16_len(tree.kt_indent_without_newline(node));
        let from_node = from_node(tree, node);
        let exceeds = |until: NodeId| base_indent_length + sum_of_text_length_until(tree, from_node, until) > self.max_line_length;

        if let Some(colon) = tree.find_child(node, COLON) {
            if exceeds(colon) {
                self.require_newline_after_leaf(ctx, node, colon);
                return;
            }
        }
        if let Some(type_reference) = tree.find_child(node, TYPE_REFERENCE) {
            if exceeds(type_reference) {
                self.require_newline_before_leaf(ctx, node, type_reference);
                return;
            }
        }
        if let Some(equal) = tree.find_child(node, EQ) {
            if exceeds(equal) {
                self.require_newline_after_leaf(ctx, node, equal);
                return;
            }
        }
        if let Some(call_expression) = tree.find_child(node, CALL_EXPRESSION) {
            if exceeds(call_expression) {
                self.require_newline_before_leaf(ctx, node, call_expression);
            }
        }
    }

    fn require_newline_before_leaf(&self, ctx: &mut FileContext<'_>, visited: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let offset = offset_before(tree, node);
        emit_with_fix(ctx, visited, offset, format!("Missing newline before \"{}\"", tree.node_text(node)), || {
            vec![upsert_whitespace_before(tree, node, self.indent_config.child_indent_of(tree, node))]
        });
    }

    fn require_newline_after_leaf(&self, ctx: &mut FileContext<'_>, visited: NodeId, node: NodeId) {
        let tree = ctx.tree;
        emit_with_fix(ctx, visited, tree.start(node) + 1, format!("Missing newline after \"{}\"", tree.node_text(node)), || {
            vec![upsert_whitespace_after(tree, node, self.indent_config.child_indent_of(tree, node))]
        });
    }
}

/// The first leaf after the indenting whitespace on the same line as the identifier of `node`
/// (`fromNode` in PropertyWrappingRule / ParameterWrappingRule).
pub(super) fn from_node(tree: &SyntaxTree, node: NodeId) -> NodeId {
    let node_first_child_leaf_or_self = tree.first_child_leaf_or_self(node);
    tree.find_child(node, IDENTIFIER)
        .and_then(|identifier| {
            tree.leaves_backwards_including_self(identifier).find(|l| {
                tree.kt_prev_leaf(*l).is_some_and(|p| tree.is_white_space_with_newline(p)) || *l == node_first_child_leaf_or_self
            })
        })
        .unwrap_or(node)
}

/// `sumOfTextLengthUntil`: length of the leaves from `from` up to and including the last leaf of
/// `until`, stopping at a whitespace containing a newline.
pub(super) fn sum_of_text_length_until(tree: &SyntaxTree, from: NodeId, until: NodeId) -> usize {
    let stop_at_leaf = tree.last_child_leaf_or_self(until);
    tree.leaves_forwards_including_self(from)
        .take_while(|l| !tree.is_white_space_with_newline(*l) && tree.kt_prev_leaf(*l) != Some(stop_at_leaf))
        .map(|l| utf16_len(tree.node_text(l)))
        .sum()
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/PropertyWrappingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::{self, LintTest};

    /// The ktlint test adds `MaxLineLengthRule`, so the max line length is the code style default
    /// (`ktlint_official`: 140) unless the test sets it.
    fn lint(id: &'static str, code: &str) -> LintTest {
        test_support::lint(id, code).max_line_length(140)
    }

    const ID: &str = "PropertyWrapping";

    /// Given that the variable name and the following colon do not fit on the same line as val or var keyword then wrap after the colon
    #[test]
    fn given_that_the_variable_name_and_the_following_colon_do_not_fit_on_the_same_line_as_val_or() {
        let code = r#"// Max line length marker:     #
val aVariableWithALooooooongName: String"#;
        let formattedcode = r#"// Max line length marker:     #
val aVariableWithALooooooongName:
    String"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_violations(&[(2, 34, "Missing newline after \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given that the type does not fit on the same line as the variable name
    #[test]
    fn given_that_the_type_does_not_fit_on_the_same_line_as_the_variable_name() {
        let code = r#"// Max line length marker:                   #
val aVariableWithALongerName: TypeWithALongName
val aVariableWithALongName2: TypeWithALongName"#;
        let formattedcode = r#"// Max line length marker:                   #
val aVariableWithALongerName:
    TypeWithALongName
val aVariableWithALongName2: TypeWithALongName"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_violations(&[(2, 30, "Missing newline before \"TypeWithALongName\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given that equals sign before the value does not fit on the same line as the type and variable name then wrap after the equals sign
    #[test]
    fn given_that_equals_sign_before_the_value_does_not_fit_on_the_same_line_as_the_type_and_vari() {
        let code = r#"// Max line length marker:                     #
val aVariableWithALongName: TypeWithALongerName = TypeWithALongName(123)
val aVariableWithALongName: TypeWithALongName2 = TypeWithALongName(123)"#;
        let formattedcode = r#"// Max line length marker:                     #
val aVariableWithALongName: TypeWithALongerName =
    TypeWithALongName(123)
val aVariableWithALongName: TypeWithALongName2 =
    TypeWithALongName(123)"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_violations(&[
            (2, 50, "Missing newline after \"=\""),
            (3, 49, "Missing newline before \"TypeWithALongName(123)\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given that the value does not fit on the same line as the type and variable name then wrap after the equals sign
    #[test]
    fn given_that_the_value_does_not_fit_on_the_same_line_as_the_type_and_variable_name_then_wrap() {
        let code = r#"// Max line length marker:                                            #
val aVariableWithALongName: TypeWithALongerName = TypeWithALongName(123)
val aVariableWithALongName: TypeWithALongName2 = TypeWithALongName(123)"#;
        let formattedcode = r#"// Max line length marker:                                            #
val aVariableWithALongName: TypeWithALongerName =
    TypeWithALongName(123)
val aVariableWithALongName: TypeWithALongName2 = TypeWithALongName(123)"#;
        let t = lint(ID, code).set_max_line_length();
        t.assert_violations(&[(2, 50, "Missing newline before \"TypeWithALongName(123)\"")]);
        t.assert_formatted(formattedcode);
    }


}
