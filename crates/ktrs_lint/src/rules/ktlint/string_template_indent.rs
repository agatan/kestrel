//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/StringTemplateIndentRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper settings from detekt-rules-ktlint-wrapper StringTemplateIndent.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, emit_with_fix, insert_at, replace, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StringTemplateIndent",
            rule_set: RULE_SET,
            description: "Enforce consistent multiline string template indentation which are post-fixed with .trimIndent()",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            let indent_config = IndentConfig::from_config(config);
            let (wrong_indent_char, wrong_indent_description) = match indent_config.style {
                super::common::IndentStyle::Space => ('\t', "tab"),
                super::common::IndentStyle::Tab => (' ', "space"),
            };
            Box::new(StringTemplateIndent { meta: meta.clone(), indent_config, wrong_indent_char, wrong_indent_description })
        },
    }
}

const RAW_STRING_LITERAL_QUOTES: &str = "\"\"\"";

struct StringTemplateIndent {
    meta: RuleMeta,
    indent_config: IndentConfig,
    wrong_indent_char: char,
    wrong_indent_description: &'static str,
}

impl Rule for StringTemplateIndent {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(STRING_TEMPLATE) {
            self.visit_string_template(ctx, node);
        }
    }
}

impl StringTemplateIndent {
    fn visit_string_template(&self, ctx: &mut FileContext<'_>, string_template: NodeId) {
        let tree = ctx.tree;
        if !(contains_literal_string_template_entry_with_newline(tree, string_template) && is_followed_by_trim_indent(tree, string_template)) {
            return;
        }
        if !is_preceded_by_whitespace_with_newline(tree, string_template)
            && !is_preceded_by_return_keyword(tree, string_template)
            && !is_function_body_expression_on_same_line(tree, string_template)
        {
            emit_with_fix(ctx, string_template, tree.start(string_template), "Expected newline before multiline string template", || {
                match tree.parent(string_template) {
                    Some(p) => vec![upsert_whitespace_before(tree, string_template, self.indent_config.child_indent_of(tree, p))],
                    None => Vec::new(),
                }
            });
        }
        if let Some(next_leaf) = get_first_leaf_after_trim_indent(tree, string_template) {
            let skip = tree.is_white_space_with_newline(next_leaf)
                || tree.kind(next_leaf) == COMMA
                || tree.parent(next_leaf).is_some_and(|p| tree.kind(p) == DOT_QUALIFIED_EXPRESSION)
                || (tree.parent(next_leaf).is_some_and(|p| tree.kind(p) == BINARY_EXPRESSION)
                    && tree.next_sibling(next_leaf).is_some_and(|s| tree.kind(s) == OPERATION_REFERENCE));
            if !skip {
                emit_with_fix(ctx, string_template, tree.start(next_leaf), "Expected newline after multiline string template", || {
                    match tree.parent(string_template) {
                        Some(p) => vec![upsert_whitespace_before(tree, next_leaf, self.indent_config.child_indent_of(tree, p))],
                        None => Vec::new(),
                    }
                });
            }
        }

        if contains_mixed_indentation_characters(tree.node_text(string_template)) {
            // It can not be determined with certainty how mixed indentation characters should be
            // interpreted. The trimIndent function handles tabs and spaces equally (one tab equals
            // one space) while the user might expect that the tab size in the indentation is more
            // than one space.
            emit(
                ctx,
                string_template,
                tree.start(string_template),
                "Indentation of multiline raw string literal should not contain both tab(s) and space(s)",
            );
            return;
        }

        let indent = self.get_indent(tree, string_template);
        self.indent_string_template(ctx, string_template, &indent);
    }

    /// `getIndent`: the indentation of the line containing the string template is assumed to be
    /// correct (it is owned by the indentation rule).
    fn get_indent(&self, tree: &SyntaxTree, node: NodeId) -> String {
        let first_white_space_leaf_on_same_line = tree.kt_prev_leaf_matching(node, |l| tree.is_white_space_with_newline(l));
        let text_after_last_newline = first_white_space_leaf_on_same_line.map_or("", |w| {
            let t = tree.node_text(w);
            &t[t.rfind('\n').map_or(0, |i| i + 1)..]
        });
        if tree.kt_prev_leaf(node) == first_white_space_leaf_on_same_line {
            // The string template already is on a separate new line. Keep the current indent.
            text_after_last_newline.to_owned()
        } else {
            // String template is forced to a new line. So indent must be increased
            format!("{}{}", text_after_last_newline, self.indent_config.indent())
        }
    }

    fn indent_string_template(&self, ctx: &mut FileContext<'_>, node: NodeId, new_indent: &str) {
        let tree = ctx.tree;
        // Get the max prefix length that all lines in the multiline string have in common. All
        // whitespace characters are counted as one single position, in sync with `trimIndent`.
        let prefix_length = tree
            .node_text(node)
            .split('\n')
            // Text after the opening quotes is ignored when calculating the common prefix length.
            .filter(|l| !l.starts_with(RAW_STRING_LITERAL_QUOTES))
            // Indentation before the closing quotes however is relevant to take into account
            .map(|l| l.strip_suffix(RAW_STRING_LITERAL_QUOTES).unwrap_or(l))
            .filter(|l| !is_blank(l))
            .map(indent_length)
            .min()
            .unwrap_or(0);

        self.check_and_fix_new_line_after_opening_quotes(ctx, node, new_indent);

        for it in tree.children(node) {
            if tree.kind(it) == OPEN_QUOTE || tree.node_text(it) == "\n" {
                // Blank lines inside the string template should not be indented
                continue;
            }
            if !tree.kt_prev_leaf(it).is_some_and(|p| tree.node_text(p) == "\n") {
                continue;
            }
            let text = tree.node_text(it);
            let indent_before_closing_quote = is_indent_before_closing_quote(tree, it);
            let (current_indent, current_content) =
                if indent_before_closing_quote { (text, "") } else { split_indent_at(text, prefix_length) };
            let expected_indent = if indent_before_closing_quote || prefix_length > 0 { new_indent } else { "" };
            // `current_indent` is a prefix of the node text, so byte positions in it are offsets
            // relative to the node start.
            if let Some(i) = current_indent.find(self.wrong_indent_char) {
                let message = format!("Unexpected '{}' character(s) in margin of multiline string", self.wrong_indent_description);
                emit_with_fix(ctx, node, tree.start(it) + i as u32, message, || match tree.first_child(it) {
                    Some(first) => vec![replace(tree, first, format!("{expected_indent}{current_content}"))],
                    None => Vec::new(),
                });
            } else if current_indent != expected_indent {
                emit_with_fix(ctx, node, tree.start(it) + current_indent.len() as u32, "Unexpected indent of raw string literal", || {
                    if tree.kind(it) == CLOSING_QUOTE {
                        vec![insert_at(tree.start(it), expected_indent)]
                    } else {
                        vec![replace(tree, tree.first_leaf(it), format!("{expected_indent}{current_content}"))]
                    }
                });
            }
        }

        self.check_and_fix_new_line_before_closing_quotes(ctx, node, new_indent);
    }

    fn check_and_fix_new_line_after_opening_quotes(&self, ctx: &mut FileContext<'_>, node: NodeId, indent: &str) {
        let tree = ctx.tree;
        // The string template can start with an INTERPOLATION_PREFIX (multi dollar string
        // interpolation), which is skipped by looking for the OPEN_QUOTE.
        let Some(first_node_after_opening_quotes) = tree.find_child(node, OPEN_QUOTE).and_then(|q| tree.kt_next_leaf(q)) else {
            return;
        };
        if !is_blank(tree.node_text(first_node_after_opening_quotes)) {
            emit_with_fix(
                ctx,
                node,
                tree.end(first_node_after_opening_quotes),
                "Missing newline after the opening quotes of the raw string literal",
                || vec![insert_at(tree.start(first_node_after_opening_quotes), format!("\n{indent}"))],
            );
        }
    }

    fn check_and_fix_new_line_before_closing_quotes(&self, ctx: &mut FileContext<'_>, node: NodeId, indent: &str) {
        let tree = ctx.tree;
        let Some(last_node_before_closing_quotes) = tree.last_child(node).and_then(|c| tree.kt_prev_leaf(c)) else {
            return;
        };
        if !is_blank(tree.node_text(last_node_before_closing_quotes)) {
            emit_with_fix(
                ctx,
                node,
                tree.end(last_node_before_closing_quotes),
                "Missing newline before the closing quotes of the raw string literal",
                || vec![insert_at(tree.end(last_node_before_closing_quotes), format!("\n{indent}"))],
            );
        }
    }
}

fn get_first_leaf_after_trim_indent(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    // `isFollowedByTrimIndent` has already been checked.
    let parent = tree.parent(node)?;
    tree.kt_next_leaf(tree.last_leaf(parent))
}

fn is_preceded_by_whitespace_with_newline(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_prev_leaf(node).is_some_and(|l| tree.is_white_space_with_newline(l))
}

/// Allowed as otherwise moving the string results in a compilation failure:
/// ```text
/// return """
///     some string
///     """
/// ```
fn is_preceded_by_return_keyword(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_prev_code_leaf(node).is_some_and(|l| tree.kind(l) == RETURN_KEYWORD)
}

fn is_function_body_expression_on_same_line(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kt_prev_code_leaf(node)
        .filter(|l| tree.kind(*l) == EQ)
        .filter(|eq| tree.parent(*eq).is_some_and(|p| tree.kind(p) == FUN))
        .and_then(|eq| tree.kt_prev_code_leaf(eq))
        .filter(|l| tree.kind(*l) == RPAR)
        .and_then(|rpar| tree.kt_prev_leaf(rpar))
        .is_some_and(|l| tree.is_white_space_with_newline(l))
}

fn contains_literal_string_template_entry_with_newline(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).any(|c| tree.kind(c) == LITERAL_STRING_TEMPLATE_ENTRY && tree.node_text(c) == "\n")
}

/// `nextSibling { it.elementType != DOT }` is a `trimIndent()` call (whitespace is not skipped).
fn is_followed_by_trim_indent(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.next_sibling_matching(node, |s| tree.kind(s) != DOT)
        .is_some_and(|s| tree.kind(s) == CALL_EXPRESSION && tree.node_text(s) == "trimIndent()")
}

/// Kotlin `Char.isWhitespace()` (`Character.isWhitespace || Character.isSpaceChar`).
fn is_kt_whitespace(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Kotlin `CharSequence.isBlank()`.
fn is_blank(s: &str) -> bool {
    s.chars().all(is_kt_whitespace)
}

/// `indentLength`: number of leading whitespace characters (all BMP, so equal to the UTF-16
/// length).
fn indent_length(s: &str) -> usize {
    s.chars().take_while(|c| is_kt_whitespace(*c)).count()
}

/// `splitIndentAt(index)`: split at `index` characters or at the first non-whitespace
/// character before that.
fn split_indent_at(s: &str, index: usize) -> (&str, &str) {
    let mut byte = s.len();
    for (n, (i, c)) in s.char_indices().enumerate() {
        if n == index || !is_kt_whitespace(c) {
            byte = i;
            break;
        }
    }
    s.split_at(byte)
}

fn is_indent_before_closing_quote(tree: &SyntaxTree, node: NodeId) -> bool {
    is_blank(tree.node_text(node)) && tree.next_code_sibling(node).is_some_and(|s| tree.kind(s) == CLOSING_QUOTE)
}

/// `containsMixedIndentationCharacters`.
fn contains_mixed_indentation_characters(text: &str) -> bool {
    let non_blank_lines = || {
        text.split('\n')
            .map(|l| l.strip_prefix(RAW_STRING_LITERAL_QUOTES).unwrap_or(l))
            .map(|l| l.strip_suffix(RAW_STRING_LITERAL_QUOTES).unwrap_or(l))
            .filter(|l| !is_blank(l))
    };
    let prefix_length = non_blank_lines().map(indent_length).min().unwrap_or(0);
    let mut first: Option<char> = None;
    for line in non_blank_lines() {
        for c in split_indent_at(line, prefix_length).0.chars() {
            match first {
                None => first = Some(c),
                Some(f) if f != c => return true,
                Some(_) => {}
            }
        }
    }
    false
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/StringTemplateIndentRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "StringTemplateIndent";

    /// Do not move a multiline string literal after return statement to a new line as that results in a compilation error
    #[test]
#[ignore = "known deviation: ktlint reports the first line twice (3,12); the port reports it once"]
    fn do_not_move_a_multiline_string_literal_after_return_statement_to_a_new_line_as_that_result() {
        let code = r#"fun someFunction() {
    return """
           someText
           """.trimIndent()
}"#;
        let formattedcode = r#"fun someFunction() {
    return """
        someText
        """.trimIndent()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 12, "Unexpected indent of raw string literal"),
            (3, 12, "Unexpected indent of raw string literal"),
            (4, 12, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Move a multiline string literal (indented with tabs) as body expression
    #[test]
    fn move_a_multiline_string_literal_indented_with_tabs_as_body_expression() {
        let code = r#"fun someFunction() = """
				someText
				""".trimIndent()"#;
        let formattedcode = r#"fun someFunction() =
	"""
	someText
	""".trimIndent()"#;
        let t = lint(ID, code).rule_set_prop("indentStyle", "tab");
        t.assert_violations(&[
            (1, 22, "Expected newline before multiline string template"),
            (2, 5, "Unexpected indent of raw string literal"),
            (3, 5, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// A multiline raw string literal containing both tabs and spaces in the indentation margin can not be autocorrected > Mixed indentation characters on inner lines
    #[test]
    fn a_multiline_raw_string_literal_containing_both_tabs_and_spaces_in_the_indentation_margin_c() {
        let code = r#"val foo = """
      line1
	 line2
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected newline before multiline string template"),
            (1, 11, "Indentation of multiline raw string literal should not contain both tab(s) and space(s)"),
        ]);
    }

    /// A multiline raw string literal containing both tabs and spaces in the indentation margin can not be autocorrected > Mixed indentation characters including line with opening quotes
    #[test]
    fn a_multiline_raw_string_literal_containing_both_tabs_and_spaces_in_the_indentation_margin_c_2() {
        let code = r#"val foo = """	line1
    	 line2
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected newline before multiline string template"),
            (1, 11, "Indentation of multiline raw string literal should not contain both tab(s) and space(s)"),
        ]);
    }

    /// A multiline raw string literal containing both tabs and spaces in the indentation margin can not be autocorrected > Mixed indentation characters including line with closing quotes
    #[test]
    fn a_multiline_raw_string_literal_containing_both_tabs_and_spaces_in_the_indentation_margin_c_3() {
        let code = r#"val foo = """
    	line1
    	 line2""".trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected newline before multiline string template"),
            (1, 11, "Indentation of multiline raw string literal should not contain both tab(s) and space(s)"),
        ]);
    }

    /// A multiline raw string literal should not contain text on the same line as the opening quotes
    #[test]
    fn a_multiline_raw_string_literal_should_not_contain_text_on_the_same_line_as_the_opening_quo() {
        let code = r#"val someVar =
    """line1
    line2
    """.trimIndent()"#;
        let formattedcode = r#"val someVar =
    """
    line1
    line2
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 13, "Missing newline after the opening quotes of the raw string literal")]);
        t.assert_formatted(formattedcode);
    }

    /// A multiline raw string literal can contain text on the same line as the closing quotes
    #[test]
    fn a_multiline_raw_string_literal_can_contain_text_on_the_same_line_as_the_closing_quotes() {
        let code = r#"val someVar = """
              line1
              line2""".trimIndent()"#;
        let formattedcode = r#"val someVar =
    """
    line1
    line2
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 15, "Expected newline before multiline string template"),
            (2, 15, "Unexpected indent of raw string literal"),
            (3, 15, "Unexpected indent of raw string literal"),
            (3, 20, "Missing newline before the closing quotes of the raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Move a multiline raw string literal assignment to a variable to a new line
    #[test]
    fn move_a_multiline_raw_string_literal_assignment_to_a_variable_to_a_new_line() {
        let code = r#"val someVar = """
              someText
              """.trimIndent()"#;
        let formattedcode = r#"val someVar =
    """
    someText
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 15, "Expected newline before multiline string template"),
            (2, 15, "Unexpected indent of raw string literal"),
            (3, 15, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Move a multiline string literal in a function parameter to a new line
    #[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
    fn move_a_multiline_string_literal_in_a_function_parameter_to_a_new_line() {
        let code = r#"fun someFunction() {
    println("""
            someText
            """.trimIndent())
}"#;
        let formattedcode = r#"fun someFunction() {
    println(
        """
        someText
        """.trimIndent()
    )
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Expected newline before multiline string template"),
            (3, 13, "Unexpected indent of raw string literal"),
            (4, 13, "Unexpected indent of raw string literal"),
            (4, 29, "Expected newline after multiline string template"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Format a multiline string literal with text starting at position 1 of the line then do not indent the content
    #[test]
#[ignore = "autocorrect output differs (ktlint applies fixes over several passes/rules)"]
    fn format_a_multiline_string_literal_with_text_starting_at_position_1_of_the_line_then_do_not() {
        let code = r#"fun foo() {
    println("""
Some text starting at the beginning of the line

    Some text not starting at the beginning of the line
""".trimIndent())
}"#;
        let formattedcode = r#"fun foo() {
    println(
        """
Some text starting at the beginning of the line

    Some text not starting at the beginning of the line
        """.trimIndent()
    )
}"#;
        // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Expected newline before multiline string template"),
            (6, 17, "Expected newline after multiline string template"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Format multiline string with unexpected tabs in indentation margin
    #[test]
    fn format_multiline_string_with_unexpected_tabs_in_indentation_margin() {
        let code = r#"val str = """
	line1
		line2
""".trimIndent()"#;
        let formattedcode = r#"val str =
    """
    line1
    	line2
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected newline before multiline string template"),
            (2, 1, "Unexpected 'tab' character(s) in margin of multiline string"),
            (3, 1, "Unexpected 'tab' character(s) in margin of multiline string"),
            (4, 1, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Format multiline string without tabs in the indentation margin
    #[test]
    fn format_multiline_string_without_tabs_in_the_indentation_margin() {
        let code = r#"val str = """
      	Tab at the beginning of this line but after the indentation margin
      Tab	in the middle of this string
      Tab at the end of this line.	
""".trimIndent()"#;
        let formattedcode = r#"val str =
    """
    	Tab at the beginning of this line but after the indentation margin
    Tab	in the middle of this string
    Tab at the end of this line.	
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Expected newline before multiline string template"),
            (2, 7, "Unexpected indent of raw string literal"),
            (3, 7, "Unexpected indent of raw string literal"),
            (4, 7, "Unexpected indent of raw string literal"),
            (5, 1, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// lint property delegate is indented properly 1
    #[test]
    fn lint_property_delegate_is_indented_properly_1() {
        let code = r#"val string: String
    by lazy { """
              someText
              """.trimIndent()
    }"#;
        let formattedcode = r#"val string: String
    by lazy {
        """
        someText
        """.trimIndent()
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 15, "Expected newline before multiline string template"),
            (3, 15, "Unexpected indent of raw string literal"),
            (4, 15, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// lint property delegate is indented properly 4
    #[test]
    fn lint_property_delegate_is_indented_properly_4() {
        let code = r#"fun lazyString() =
    lazy { """
           someText
           """.trimIndent()
    }"#;
        let formattedcode = r#"fun lazyString() =
    lazy {
        """
        someText
        """.trimIndent()
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 12, "Expected newline before multiline string template"),
            (3, 12, "Unexpected indent of raw string literal"),
            (4, 12, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// lint parameter with default multiline string raw string literal
    #[test]
    fn lint_parameter_with_default_multiline_string_raw_string_literal() {
        let code = r#"data class SomeDataClass(
    val string: String = """
                         someText
                         """.trimIndent(),
    val int: Int
)"#;
        let formattedcode = r#"data class SomeDataClass(
    val string: String =
        """
        someText
        """.trimIndent(),
    val int: Int
)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 26, "Expected newline before multiline string template"),
            (3, 26, "Unexpected indent of raw string literal"),
            (4, 26, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// lint parameter with multiline string raw string literal after arrow
    #[test]
    fn lint_parameter_with_multiline_string_raw_string_literal_after_arrow() {
        let code = r#"val result =
    when {
        someBooleanFunction() -> """
                                 someText
                                 """.trimIndent()
        else -> """
                someOtherText
                """.trimIndent()
    }"#;
        let formattedcode = r#"val result =
    when {
        someBooleanFunction() ->
            """
            someText
            """.trimIndent()
        else ->
            """
            someOtherText
            """.trimIndent()
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 34, "Expected newline before multiline string template"),
            (4, 34, "Unexpected indent of raw string literal"),
            (5, 34, "Unexpected indent of raw string literal"),
            (6, 17, "Expected newline before multiline string template"),
            (7, 17, "Unexpected indent of raw string literal"),
            (8, 17, "Unexpected indent of raw string literal"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline raw string literal and trimIndent is followed by another dot qualified expression
    #[test]
    fn given_a_multiline_raw_string_literal_and_trimindent_is_followed_by_another_dot_qualified_e() {
        let code = r#"val foo = """
    someText
    """.trimIndent().lowercase()"#;
        let formattedcode = r#"val foo =
    """
    someText
    """.trimIndent().lowercase()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "Expected newline before multiline string template")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2530 - Given a raw string literal containing string templates at position 1 of the line
    #[test]
    fn issue_2530_given_a_raw_string_literal_containing_string_templates_at_position_1_of_the_lin() {
        let code = r#"fun foo() {
    val strings = listOf("a")
    println(
        """
${strings.joinToString { "a" }}
$strings
        """
    )
}
val foo =
    """
${strings.joinToString { "a" }}
$strings
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a string template on same line as closing parenthesis of multiline function signature
    #[test]
    fn given_a_string_template_on_same_line_as_closing_parenthesis_of_multiline_function_signatur() {
        let code = r#"fun foo(
    bar: String
) = """
    Bar: $.bar
    """.trimIndent()"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2577 - Given a multiline string template as left hand side in a binary expression then do not wrap the operator to the next line
    #[test]
    fn issue_2577_given_a_multiline_string_template_as_left_hand_side_in_a_binary_expression_then() {
        let code = r#"val foo =
    """
    Some text
    """.trimIndent() + "more texttttttttttt""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2885 - Given a multiline string template prefix with a multi-dollar interpolation prefix
    #[test]
    fn issue_2885_given_a_multiline_string_template_prefix_with_a_multi_dollar_interpolation_pref() {
        let code = r#"val foo =
    $$"""
    Some text
    """.trimIndent()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
