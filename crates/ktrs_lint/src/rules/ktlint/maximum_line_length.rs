//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MaxLineLengthRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper MaximumLineLength.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, max_line_length, MAX_LINE_LENGTH_OFF, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MaximumLineLength",
            rule_set: RULE_SET,
            description: "Reports lines with exceeded length",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(MaximumLineLength { meta: meta.clone(), max_line_length: max_line_length(config), ignore_back_ticked_identifier: config.bool_or("ignoreBackTickedIdentifier", false) }),
    }
}

struct MaximumLineLength {
    meta: RuleMeta,
    max_line_length: usize,
    /// `IGNORE_BACKTICKED_IDENTIFIER_PROPERTY`.
    ignore_back_ticked_identifier: bool,
}

impl Rule for MaximumLineLength {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        if self.max_line_length == MAX_LINE_LENGTH_OFF {
            return;
        }
        let tree = ctx.tree;
        let text = ctx.text();
        // ktlint's line length is measured on a substring of a single physical line, so a file
        // without a physical line longer than the limit cannot have a violation.
        if !text.split('\n').any(|l| utf16_len(l) > self.max_line_length) {
            return;
        }
        for i in 0..tree.len() as u32 {
            let node = NodeId(i);
            let n = tree.node(node);
            if !n.kind.is_token() || n.kind == WHITE_SPACE || n.start == n.end {
                continue;
            }
            if !tree.kt_next_leaf(node).is_none_or(|l| tree.is_white_space_with_newline(l)) {
                continue;
            }
            let leaves = tree.leaves_on_line(node);
            if self.line_length(tree, &leaves) <= self.max_line_length {
                continue;
            }
            if tree.is_part_of(node, PACKAGE_DIRECTIVE)
                || tree.is_part_of(node, IMPORT_DIRECTIVE)
                || n.kind == DOC_COMMENT
                || is_part_of_raw_multi_line_string(tree, node)
                || is_line_only_containing_single_template_string(tree, node)
                || (n.kind == COMMA && tree.kt_prev_leaf(node).is_some_and(|p| is_line_only_containing_single_template_string(tree, p)))
                || (tree.is_part_of_comment(node) && tree.kt_prev_leaf(node).is_none_or(|p| tree.is_white_space_with_newline(p)))
            {
                continue;
            }
            let Some(&first) = leaves.first() else { continue };
            let offset = advance_utf16(text, tree.start(first), self.max_line_length + 1);
            emit(ctx, node, offset, format!("Exceeded max line length ({})", self.max_line_length));
        }
    }
}

impl MaximumLineLength {
    fn line_length(&self, tree: &SyntaxTree, leaves: &[NodeId]) -> usize {
        if !self.ignore_back_ticked_identifier {
            return tree.line_length(leaves);
        }
        let filtered: Vec<NodeId> = leaves
            .iter()
            .copied()
            .filter(|&l| {
                let t = tree.node_text(l);
                // BACKTICKED_IDENTIFIER_REGEX = "`.*`" (full match)
                !(tree.kind(l) == IDENTIFIER && t.len() >= 2 && t.starts_with('`') && t.ends_with('`') && !t.contains('\n'))
            })
            .collect();
        if filtered.first() != leaves.first() {
            // The first leaf must start the line (`lineLength` precondition); a backticked
            // identifier can never be that leaf.
            return tree.line_length(leaves);
        }
        tree.line_length(&filtered)
    }
}

/// Byte offset reached from `start` after `units` UTF-16 code units (clamped to the text).
fn advance_utf16(text: &str, start: u32, units: usize) -> u32 {
    let mut remaining = units;
    let mut pos = start as usize;
    for c in text[pos..].chars() {
        if remaining == 0 {
            break;
        }
        remaining = remaining.saturating_sub(c.len_utf16());
        pos += c.len_utf8();
    }
    pos as u32
}

/// `isPartOfRawMultiLineString()`.
fn is_part_of_raw_multi_line_string(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.ancestor_of_kind(node, STRING_TEMPLATE)
        .is_some_and(|t| tree.first_child(t).is_some_and(|f| tree.node_text(f) == "\"\"\"") && tree.text_contains(t, '\n'))
}

/// `isLineOnlyContainingSingleTemplateString()`.
fn is_line_only_containing_single_template_string(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node)
        .filter(|p| tree.kind(*p) == STRING_TEMPLATE)
        .is_some_and(|t| tree.kt_prev_leaf(t).is_none_or(|l| tree.is_white_space_with_newline(l)))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MaxLineLengthRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "MaximumLineLength";

/// Given some code that exceeds the max line length then return a lint error
#[test]
fn given_some_code_that_exceeds_the_max_line_length_then_return_a_lint_error() {
    let code = r#"// Max line length marker:                   #
val fooooooooooooooo = "fooooooooooooooooooooo"
val foooooooooooooo = "foooooooooooooooooooo" // some comment"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 47, "Exceeded max line length (46)"),
        (3, 47, "Exceeded max line length (46)"),
    ]);
}

/// Given code that exceeds the max line length but for which no lint error should be returned > Given a package statement that that exceeds the max line length then do not return a lint error
#[test]
fn given_code_that_exceeds_the_max_line_length_but_for_which_no_lint_error_should_be_returned() {
    let code = r#"// Max line length marker:      #
package com.toooooooooooooooo.long"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given code that exceeds the max line length but for which no lint error should be returned > Given an import statement that that exceeds the max line length then do not return a lint error
#[test]
fn given_code_that_exceeds_the_max_line_length_but_for_which_no_lint_error_should_be_returned_2() {
    let code = r#"// Max line length marker:      #
import com.toooooooooooooooo.long"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given code that exceeds the max line length but for which no lint error should be returned > Given a multiline string which exceeds the max line length then do not return a lint error
#[test]
fn given_code_that_exceeds_the_max_line_length_but_for_which_no_lint_error_should_be_returned_3() {
    let code = r#"// Max line length marker:      #
val foo =
    """
    foooooooooooooooooooooooooooooooooo
    """"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given code that exceeds the max line length but for which no lint error should be returned > Given a single line string which exceeds the max line length, and which has no other non-whitespace elements on the same line then do not return a lint error
#[test]
fn given_code_that_exceeds_the_max_line_length_but_for_which_no_lint_error_should_be_returned_4() {
    let code = r#"// Max line length marker:          #
fun foo() {
    logger.info {
        "fooooooooooooooooooooooooooo"
    }
    logger.info {
        "foo" + "oooooooooooooooooooo"
    }
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(7, 38, "Exceeded max line length (37)")]);
}

/// Given code that exceeds the max line length but for which no lint error should be returned > Given a block comment which exceeds the max line length then do not return a lint error
#[test]
fn given_code_that_exceeds_the_max_line_length_but_for_which_no_lint_error_should_be_returned_5() {
    let code = r#"// Max line length marker:      #
/*
 * This block comment exceeds the max line length
 */"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given code that exceeds the max line length but for which no lint error should be returned > Given a KDoc which exceeds the max line length then do not return a lint error
#[test]
fn given_code_that_exceeds_the_max_line_length_but_for_which_no_lint_error_should_be_returned_6() {
    let code = r#"// Max line length marker:      #
/**
 * This block comment exceeds the max line length
 */"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given some error suppression > Given code that is suppressed then do no return lint errors for lines in this block
#[test]
fn given_some_error_suppression_given_code_that_is_suppressed_then_do_no_return_lint_errors_f() {
    let code = r#"// Max line length marker:                     #
fun foo() {
    println("teeeeeeeeeeeeeeeeeeeeeeeeeeeeeeext")
    @Suppress("ktlint:standard:max-line-length")
    println("teeeeeeeeeeeeeeeeeeeeeeeeeeeeeeext")
    println("teeeeeeeeeeeeeeeeeeeeeeeeeeeeeeext")
}"#;
    // Deviation from the ktlint test: ktlint's own `@Suppress("ktlint:...")` handling is a rule
    // engine feature that detekt's wrapper does not use, so line 5 is reported; detekt's
    // `@Suppress("MaximumLineLength")` does suppress it.
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 49, "Exceeded max line length (48)"),
        (5, 49, "Exceeded max line length (48)"),
        (6, 49, "Exceeded max line length (48)"),
    ]);
    let detekt = code.replace("ktlint:standard:max-line-length", "MaximumLineLength");
    lint(ID, &detekt).set_max_line_length().assert_violations(&[
        (3, 49, "Exceeded max line length (48)"),
        (6, 49, "Exceeded max line length (48)"),
    ]);
}

/// Given a string between backticks > Given some text wrapped between backticks which causes the line length to be exceeded then do not return a lint error for that line
#[test]
fn given_a_string_between_backticks_given_some_text_wrapped_between_backticks_which_causes_th() {
    let code = r#"// Max line length marker:          #
@Test
fun `Some too long test description between backticks`() {
    println("teeeeeeeeeeeeeeeeeeeext")
}"#;
    let t = lint(ID, code).set_max_line_length().prop("ignoreBackTickedIdentifier", "true");
    t.assert_violations(&[(4, 38, "Exceeded max line length (37)")]);
}

/// Given a string between backticks > Given some text wrapped between backticks which is ignored but still the line length is exceeded with remainder of text then do return a lint error
#[test]
fn given_a_string_between_backticks_given_some_text_wrapped_between_backticks_which_is_ignore() {
    let code = r#"// Max line length marker:          #
@Test
fun `Some too long test description between backticks`(looooooooongParameterName: String) {
    println("teeeeeeeeeeeeeeeeeeeext")
}"#;
    let t = lint(ID, code).set_max_line_length().prop("ignoreBackTickedIdentifier", "true");
    t.assert_violations(&[
        (3, 38, "Exceeded max line length (37)"),
        (4, 38, "Exceeded max line length (37)"),
    ]);
}

/// testLintOff
#[test]
fn testlintoff() {
    let code = format!("// some{}comment", " long ".repeat(100));
    // `max_line_length = off`: the wrapper takes an Int; a non-positive value disables the rule.
    lint(ID, &code).prop("maxLineLength", "0").assert_no_violations();
}

/// Given a block comment at the start of the file
#[test]
fn given_a_block_comment_at_the_start_of_the_file() {
    let code = r#"/*
 * Some comment for which the individual
 * lines do not exceed the max line, but
 * the total length of the comment does.
 */"#;
    let t = lint(ID, code).max_line_length(40);
    t.assert_no_violations();
}

/// Given a line containing a string template followed by comma then do not report it
#[test]
fn given_a_line_containing_a_string_template_followed_by_comma_then_do_not_report_it() {
    let code = r#"// Max line length marker:                                      #
fun foo() {
    throw SomeException(
        "A long exception message followed by a comma-----------",
        e,
    )
    // or
    throw SomeException(
        "A long exception message followed by a (trailing) comma",
    )
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}
}
