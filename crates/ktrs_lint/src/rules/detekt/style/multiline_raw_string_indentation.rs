//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/MultilineRawStringIndentation.kt
//! (and `isRawStringWithLineBreak`/`isTrimmed` from TrimMultilineRawString.kt)
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultilineRawStringIndentation",
            rule_set: "style",
            description: "The indentation of the raw String should be consistent",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(MultilineRawStringIndentation {
                meta: meta.clone(),
                indent_size: config.int_or("indentSize", 4),
                trimming_methods: config.str_list_or("trimmingMethods", &["trimIndent", "trimMargin"]),
            })
        },
    }
}

struct MultilineRawStringIndentation {
    meta: RuleMeta,
    indent_size: i64,
    trimming_methods: Vec<String>,
}

/// A source line: byte offset of its start and its text (without the line break).
#[derive(Clone, Copy)]
struct Line<'a> {
    start: u32,
    text: &'a str,
}

impl Line<'_> {
    fn indent(&self) -> i64 {
        count_indent(self.text)
    }
    /// Offset of the 1-based `column` (detekt computes offsets arithmetically, even past the
    /// end of the line).
    fn offset(&self, column: i64) -> u32 {
        (self.start as i64 + column - 1) as u32
    }
    fn end(&self) -> u32 {
        self.start + self.text.len() as u32
    }
}

impl Rule for MultilineRawStringIndentation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &template in ctx.nodes(STRING_TEMPLATE) {
            if !is_raw_string_with_line_break(t, template) || !is_trimmed(t, template, &self.trimming_methods) {
                continue;
            }
            if !is_surrounded_by_line_breaks(t, template) {
                ctx.report(template, "A multiline raw string should start with a break line and should end with another");
                continue;
            }
            let lines = lines_of(t, template);
            let base_indent = lines[0].indent();
            let content = &lines[1..lines.len() - 1];
            self.check_content(ctx, template, base_indent + self.indent_size, content);
            check_closing(ctx, template, base_indent, lines[lines.len() - 1]);
        }
    }
}

impl MultilineRawStringIndentation {
    fn check_content(&self, ctx: &mut FileContext<'_>, template: NodeId, desired: i64, content: &[Line<'_>]) {
        let (Some(first), Some(last)) = (content.first(), content.last()) else { return };
        let mut reported = false;
        for line in content {
            let current = line.indent();
            if !line.text.is_empty() && current < desired {
                let start_column = if line.text.trim().is_empty() { 1 } else { current + 1 };
                ctx.report_range(template, line.offset(start_column), line.end(), message(desired, current));
                reported = true;
            }
        }
        if !reported && !content.iter().any(|l| l.indent() == desired) {
            let min = content.iter().map(Line::indent).min().unwrap_or(0);
            ctx.report_range(template, first.offset(desired + 1), last.end(), message(desired, min));
        }
    }
}

fn check_closing(ctx: &mut FileContext<'_>, template: NodeId, desired: i64, line: Line<'_>) {
    let current = line.indent();
    if current == desired {
        return;
    }
    let (start, end) = if current < desired {
        (line.offset(current + 1), line.offset(current + "\"\"\"".len() as i64 + 1))
    } else {
        (line.offset(desired + 1), line.offset(current + 1))
    };
    ctx.report_range(template, start, end, message(desired, current));
}

fn message(desired: i64, current: i64) -> String {
    format!("The indentation should be {desired} but it is {current}.")
}

fn count_indent(s: &str) -> i64 {
    s.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count() as i64
}

/// The full source lines spanned by `template` (first line includes the text before it).
fn lines_of<'a>(t: &'a SyntaxTree, template: NodeId) -> Vec<Line<'a>> {
    let text = t.text();
    let n = t.node(template);
    let first_start = text[..n.start as usize].rfind('\n').map_or(0, |i| i + 1);
    let count = t.node_text(template).matches('\n').count() + 1;
    let mut lines = Vec::with_capacity(count);
    let mut start = first_start;
    for _ in 0..count {
        let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let line = &text[start..end];
        lines.push(Line { start: start as u32, text: line.strip_suffix('\r').unwrap_or(line) });
        start = (end + 1).min(text.len());
    }
    lines
}

/// `isRawStringWithLineBreak`.
pub(super) fn is_raw_string_with_line_break(t: &SyntaxTree, template: NodeId) -> bool {
    let text = t.node_text(template);
    text.starts_with("\"\"\"")
        && text.ends_with("\"\"\"")
        && t.children(template).any(|e| t.kind(e) == LITERAL_STRING_TEMPLATE_ENTRY && t.node_text(e).contains('\n'))
}

/// `isTrimmed`: the template is the receiver of a call to one of `trimming_methods`.
pub(super) fn is_trimmed(t: &SyntaxTree, template: NodeId, trimming_methods: &[String]) -> bool {
    let Some(q) = t.parent(template).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)) else {
        return false;
    };
    if t.receiver_expression(q) != Some(template) {
        return false;
    }
    t.selector_expression(q)
        .filter(|s| t.kind(*s) == CALL_EXPRESSION)
        .and_then(|call| t.callee_expression(call))
        .is_some_and(|callee| trimming_methods.iter().any(|m| m == t.node_text(callee)))
}

fn is_surrounded_by_line_breaks(t: &SyntaxTree, template: NodeId) -> bool {
    let entries = t.string_entries(template);
    let is_blank_or_line_break = |e: &NodeId| {
        t.kind(*e) == LITERAL_STRING_TEMPLATE_ENTRY && {
            let text = t.node_text(*e);
            text.bytes().all(|b| matches!(b, b' ' | b'\t')) || text == "\n"
        }
    };
    let is_line_break = |e: &NodeId| t.node_text(*e) == "\n";
    entries.iter().take_while(|e| is_blank_or_line_break(e)).any(is_line_break)
        && entries.iter().rev().take_while(|e| is_blank_or_line_break(e)).any(is_line_break)
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/MultilineRawStringIndentationSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint, lint_with, reported_texts, trim_indent};

    fn check(code: &str) -> (String, Vec<Issue>) {
        let code = trim_indent(code);
        let findings = lint(super::provider(), &code);
        (code, findings)
    }

    fn range(i: &Issue) -> (u32, u32, u32, u32) {
        (i.line, i.column, i.end_line, i.end_column)
    }

    #[test]
    fn opening_not_starting_line_raise_multiline_raw_string_without_indentation() {
        let (code, findings) = check(
            r#"
            val a = """
            Hello world!
            """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (2, 1, 2, 13));
        assert_eq!(reported_texts(&findings, &code), ["Hello world!"]);
    }

    #[test]
    fn opening_not_starting_line_raise_multiline_raw_strings_without_indentation() {
        let (code, findings) = check(
            r#"
            val a = """
            Hello world!
            How are you?
            """.trimIndent()
            "#,
        );
        assert_eq!(reported_texts(&findings, &code), ["Hello world!", "How are you?"]);
    }

    #[test]
    fn opening_not_starting_line_raise_multiline_raw_strings_without_right_indentation() {
        let (code, findings) = check(
            r#"
            val a = """
             Hello world!
                How are you?
            """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (2, 2, 2, 14));
        assert_eq!(reported_texts(&findings, &code), ["Hello world!"]);
    }

    #[test]
    fn opening_not_starting_line_raise_multiline_raw_strings_with_too_much_indentation() {
        let (code, findings) = check(
            r#"
            val a = """
                 Hello world!
                 How are you?
            """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (2, 5, 3, 18));
        assert_eq!(reported_texts(&findings, &code), [" Hello world!\n     How are you?"]);
    }

    #[test]
    fn opening_not_starting_line_dont_raise_if_one_has_correct_indentation_and_the_other_more() {
        let (_, findings) = check(
            r#"
            val a = """
                  Hello world!
                How are you?
            """.trimIndent()
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn opening_not_starting_line_dont_raise_if_all_have_the_correct_indentation() {
        let code = "val a = \"\"\"\n    Hello world!\n    \n    How are you?\n\"\"\".trimIndent()";
        assert!(lint(super::provider(), code).is_empty());
    }

    #[test]
    fn opening_not_starting_line_dont_raise_if_all_have_the_correct_indentation_or_empty() {
        let code = "val a = \"\"\"\n    Hello world!\n\n    How are you?\n\"\"\".trimIndent()";
        assert!(lint(super::provider(), code).is_empty());
    }

    #[test]
    fn opening_not_starting_line_raise_if_a_blank_line_doesnt_have_the_minimum_indentation() {
        let code = "val a = \"\"\"\n    Hello world!\n  \n\"\"\".trimIndent()";
        let findings = lint(super::provider(), code);
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (3, 1, 3, 3));
    }

    #[test]
    fn opening_not_starting_line_raise_multiline_raw_strings_with_indentation_on_closing() {
        let (_, findings) = check(
            r#"
            val a = """
                Hello world!
                How are you?
                """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (4, 1, 4, 5));
    }

    #[test]
    fn opening_starts_line_raise_multiline_raw_string_without_indentation() {
        let (_, findings) = check(
            r#"
            val a =
                """
                Hello world!
                """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (3, 5, 3, 17));
    }

    #[test]
    fn opening_starts_line_raise_multiline_raw_strings_without_indentation() {
        let (_, findings) = check(
            r#"
            val a =
                """
                Hello world!
                How are you?
                """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 2);
    }

    #[test]
    fn opening_starts_line_raise_multiline_raw_strings_without_right_indentation() {
        let (_, findings) = check(
            r#"
            val a =
                """
                 Hello world!
                    How are you?
                """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (3, 6, 3, 18));
    }

    #[test]
    fn opening_starts_line_raise_multiline_raw_strings_with_too_much_indentation() {
        let (code, findings) = check(
            r#"
            val a =
                """
                     Hello world!
                     How are you?
                """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (3, 9, 4, 22));
        assert_eq!(reported_texts(&findings, &code), [" Hello world!\n         How are you?"]);
    }

    #[test]
    fn opening_starts_line_dont_raise_if_one_has_correct_indentation_and_the_other_more() {
        let (_, findings) = check(
            r#"
            val a =
                """
                      Hello world!
                    How are you?
                """.trimIndent()
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn opening_starts_line_dont_raise_if_all_have_the_correct_indentation() {
        let (_, findings) = check(
            r#"
            val a =
                """
                    Hello world!
                    How are you?
                """.trimIndent()
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn opening_starts_line_raise_multiline_raw_strings_with_too_much_indentation_on_closing() {
        let (_, findings) = check(
            r#"
            val a =
                """
                    Hello world!
                    How are you?
                    """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (5, 5, 5, 9));
    }

    #[test]
    fn opening_starts_line_raise_multiline_raw_strings_with_too_little_indentation_on_closing() {
        let (_, findings) = check(
            r#"
            val a =
                """
                    Hello world!
                    How are you?
              """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(range(&findings[0]), (5, 3, 5, 6));
    }

    #[test]
    fn doesnt_raise_multiline_raw_strings_without_trim() {
        let (_, findings) = check(
            r#"
            val a = """
            Hello world!
            """
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn dont_raise_one_line_raw_strings() {
        assert!(lint(super::provider(), r#"val a = """Hello world!""""#).is_empty());
    }

    #[test]
    fn doesnt_raise_if_it_is_not_a_raw_string() {
        assert!(lint(super::provider(), r#"val a = "Hello world!""#).is_empty());
    }

    #[test]
    fn dont_raise_if_it_is_empty() {
        assert!(lint(super::provider(), "val a = \"\"\"\n\"\"\".trimIndent()").is_empty());
    }

    #[test]
    fn dont_raise_if_it_has_no_line_breaks() {
        assert!(lint(super::provider(), r#"val a = """Hello world!""".trimIndent()"#).is_empty());
    }

    #[test]
    fn dont_raise_multiline_raw_strings_if_all_have_the_correct_indentation_tabs() {
        let code = [
            "fun respond(content: String, status: Int) {}",
            "fun redirect(accessToken: String, refreshToken: String) {",
            "\trespond(",
            "\t\tcontent = \"\"\"",
            "\t\t\t{",
            "\t\t\t    \"access_token\": \"${accessToken}\",",
            "\t\t\t    \"token_type\": \"fake_token_type\",",
            "\t\t\t    \"expires_in\": 3600,",
            "\t\t\t    \"refresh_token\": \"${refreshToken}\"",
            "\t\t\t}",
            "\t\t\"\"\".trimIndent(),",
            "\t\tstatus = 302",
            "\t)",
            "}",
        ]
        .join("\n");
        assert!(lint_with(super::provider(), "indentSize: 1", &code).is_empty());
    }

    #[test]
    fn raise_missing_break_line_start() {
        let (_, findings) = check(
            r#"
            val a = """Hello world!
                Hola mundo!
            """.trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn raise_missing_break_line_end() {
        let (_, findings) = check(
            r#"
            val a = """
                Hello world!
                Hola mundo!""".trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn raise_missing_break_line_both() {
        let (_, findings) = check(
            r#"
            val a = """Hello world!
                Hola mundo!""".trimIndent()
            "#,
        );
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn dont_raise_multiline_raw_string_when_correct() {
        let (_, findings) = check(
            r#"
            val a = """
                Hello world!
                Hola mundo!
            """.trimIndent()
            "#,
        );
        assert!(findings.is_empty());
    }
}
