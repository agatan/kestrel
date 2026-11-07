//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/StringShouldBeRawString.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const ALLOWED_METHODS: &[&str] = &["replaceIndent", "prependIndent"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StringShouldBeRawString",
            rule_set: "style",
            description: "The string can be converted to raw string.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(StringShouldBeRawString {
                meta: meta.clone(),
                max_escaped_character_count: config.int_or("maxEscapedCharacterCount", 2),
                ignored_characters: config.str_list_or("ignoredCharacters", &[]),
            })
        },
    }
}

struct StringShouldBeRawString {
    meta: RuleMeta,
    max_escaped_character_count: i64,
    ignored_characters: Vec<String>,
}

impl Rule for StringShouldBeRawString {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &template in ctx.nodes(STRING_TEMPLATE) {
            let call = t.strict_parent_of_kinds(template, &[CALL_EXPRESSION]);
            if call.and_then(|c| t.callee_expression(c)).is_some_and(|c| ALLOWED_METHODS.contains(&t.node_text(c))) {
                continue;
            }
            if is_only_escaped_quotes(t.node_text(template)) {
                continue;
            }
            let expression_parent = t.ancestors(template).find(|a| t.kind(*a) != PARENTHESIZED);
            let root = root_expression(t, template);
            let parent_is_binary = expression_parent.is_some_and(|p| t.kind(p) == BINARY_EXPRESSION);
            if parent_is_binary && !root.is_some_and(|r| is_pivot_element(t, template, r)) {
                continue;
            }
            let escapes = match root {
                Some(r) => self.count_escapes(t, r),
                None => 0,
            };
            if escapes as i64 > self.max_escaped_character_count {
                ctx.report(root.unwrap_or(template), "String with escape characters should be converted to raw string");
            }
        }
    }
}

impl StringShouldBeRawString {
    /// Matches of `\\[t"\\n]` that are not ignored, in the non-raw strings of the `+` tree.
    fn count_escapes(&self, t: &SyntaxTree, root: NodeId) -> usize {
        let mut strings = Vec::new();
        string_sequence(t, root, &mut strings);
        strings
            .into_iter()
            .map(|s| t.node_text(s))
            .filter(|text| !(text.starts_with("\"\"\"") && text.ends_with("\"\"\"")))
            .map(|text| escape_chars(text).filter(|e| !self.ignored_characters.iter().any(|i| i == e)).count())
            .sum()
    }
}

/// `"(?:\\")*"` (full match).
fn is_only_escaped_quotes(text: &str) -> bool {
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .is_some_and(|inner| inner.len() % 2 == 0 && inner.as_bytes().chunks(2).all(|c| c == b"\\\""))
}

/// Non-overlapping matches of `\\[t"\\n]`, left to right.
fn escape_chars(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i + 1 < bytes.len() {
            if bytes[i] == b'\\' && matches!(bytes[i + 1], b't' | b'"' | b'\\' | b'n') {
                i += 2;
                return Some(&text[i - 2..i]);
            }
            i += 1;
        }
        None
    })
}

/// `getRootExpression`: the closest binary/parenthesized/string-template ancestor-or-self whose
/// parent is neither binary nor parenthesized, deparenthesized.
fn root_expression(t: &SyntaxTree, template: NodeId) -> Option<NodeId> {
    let is_chain = |id: NodeId| matches!(t.kind(id), BINARY_EXPRESSION | PARENTHESIZED);
    std::iter::once(template)
        .chain(t.ancestors(template))
        .find(|e| (is_chain(*e) || t.kind(*e) == STRING_TEMPLATE) && t.parent(*e).is_none_or(|p| !is_chain(p)))
        .map(|e| t.deparenthesize(e))
}

fn is_pivot_element(t: &SyntaxTree, template: NodeId, root: NodeId) -> bool {
    let left_most = most_element(t, root, true);
    let pivot = if t.kind(left_most) == STRING_TEMPLATE { left_most } else { most_element(t, root, false) };
    pivot == template
}

/// `leftMostElementOfLeftSubtree` / `rightMostElementOfRightSubtree`.
fn most_element(t: &SyntaxTree, mut e: NodeId, left: bool) -> NodeId {
    while t.kind(e) == BINARY_EXPRESSION {
        let child = if left { t.binary_left(e) } else { t.binary_right(e) };
        match child {
            Some(c) => e = t.deparenthesize(c),
            None => break,
        }
    }
    e
}

/// The string templates of a (possibly nested) binary expression tree.
fn string_sequence(t: &SyntaxTree, e: NodeId, out: &mut Vec<NodeId>) {
    match t.kind(e) {
        STRING_TEMPLATE => out.push(e),
        BINARY_EXPRESSION => {
            if let Some(l) = t.binary_left(e) {
                string_sequence(t, t.deparenthesize(l), out);
            }
            if let Some(r) = t.binary_right(e) {
                string_sequence(t, t.deparenthesize(r), out);
            }
        }
        _ => {}
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/StringShouldBeRawStringSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint_with, starts, trim_indent};

    const JSON: &str = r#""{\n" +
"  \"window\": {\n" +
"    \"title\": \"Sample Quantum With AI and ML Widget\",\n" +
"    \"name\": \"main_window\",\n" +
"    \"width\": 500,\n" +
"    \"height\": 500\n" +
"  }\n" +
"}""#;

    const REGEX: &str = r#""\"[^\"\\\\\\n]*(?:\\\\.[^\"\\\\\\n]*)*\"""#;

    /// `getViolations()`: template, maxEscapedCharacterCount, allowed characters.
    fn violations() -> Vec<(String, i64, Vec<&'static str>)> {
        vec![
            (REGEX.to_owned(), 0, vec![r"\\", r"\n", r#"\""#]),
            (JSON.to_owned(), 2, vec![r"\n", r#"\""#]),
            (format!("    {JSON}"), 2, vec![r"\n", r#"\""#]),
            (
                [
                    r#"        "{\n" +"#,
                    r#""  \"window\": {\n" +"#,
                    r#"  "    \"title\": \"Sample Quantum With AI and ML Widget\",\n" +"#,
                    r#"   "    \"name\": \"main_window\",\n" +"#,
                    r#" "    \"width\": 500,\n" +"#,
                    r#"  "    \"height\": 500\n" +"#,
                    r#"                            "  }\n" +"#,
                    r#"                            "}""#,
                ]
                .join("\n"),
                2,
                vec![r"\n", r#"\""#],
            ),
            ("\"abc\" + \n\n\n\n\"efg\" + \n\n\n\"\\n\\n\\n\"".to_owned(), 0, vec![r"\n"]),
            (r#""In java new line char is \n""#.to_owned(), 0, vec![r"\n"]),
            (r#"("In java new line char is \n")"#.to_owned(), 0, vec![r"\n"]),
            (r#"("\n") + ("\n") + ("\n")"#.to_owned(), 0, vec![r"\n"]),
            (r#"("\n" + "\n") + ("\n" + "\n")"#.to_owned(), 0, vec![r"\n"]),
            (r#"("\n") + ("\n") + ((("\n")))"#.to_owned(), 0, vec![r"\n"]),
            (r#"("\n") + ((("\n"))) + ("\n")"#.to_owned(), 0, vec![r"\n"]),
            (r#"((("\n"))) + ("\n") + ("\n")"#.to_owned(), 0, vec![r"\n"]),
            ("            (\"\\n\") + (\n    (\"\\n\") + (\"\\n\")\n)".to_owned(), 2, vec![r"\n"]),
            ("(\n    (\"\\n\") + (\"\\n\")\n)  + (\"\\n\")".to_owned(), 0, vec![r"\n"]),
            (r#""\n \\".isEmpty()"#.to_owned(), 0, vec![r"\n", r"\\"]),
        ]
    }

    /// `getNonViolations()`.
    fn non_violations() -> Vec<(String, i64)> {
        vec![
            (r#""""\t\t\t""""#.to_owned(), 0),
            (r#""""\\\""""#.to_owned(), 0),
            (r#""""Normal and long string""""#.to_owned(), 0),
            (r#""Normal and long string""#.to_owned(), 0),
            (r#""""In java new line char is \n""""#.to_owned(), 0),
            (r#""""This is point number $i In java new line char is \n""""#.to_owned(), 0),
            ("\"\"\"\nabc\n\nefg\n\nhij\n\"\"\"".to_owned(), 2),
            (
                [
                    r#"""""#,
                    r#"  {"#,
                    r#"      "window": {"#,
                    r#"        "title": "Sample Quantum With AI and ML Widget","#,
                    r#"        "name": "main_window","#,
                    r#"        "width": 500,"#,
                    r#"        "height": 500"#,
                    r#"      }"#,
                    r#"  }"#,
                    r#"""""#,
                ]
                .join("\n"),
                0,
            ),
            ("\"abc\" + \n\n\n\n\"efg\" + \n\n\n\"hij\"".to_owned(), 0),
        ]
    }

    /// `getNonViolationsDueToMaxEscapedCharacterCount()`.
    fn non_violations_due_to_max() -> Vec<(String, i64, Vec<&'static str>)> {
        vec![
            (r#""\t\t\t""#.to_owned(), 3, vec![r"\t"]),
            (r#""\\\\\\""#.to_owned(), 3, vec![r"\\"]),
            (r#" "abc" + "\n" + "efg" + "\n" + "hij\n"  "#.to_owned(), 3, vec![r"\n"]),
            (REGEX.to_owned(), 12, vec![r"\n", r"\\", r#"\""#]),
            (r#""In java new line char is \n""#.to_owned(), 1, vec![r"\n"]),
            (r#""This is point number $i In java new line char is \n""#.to_owned(), 1, vec![r"\n"]),
            (r#" "abc" + "\n" + "efg" + "\n" + "hij"  "#.to_owned(), 2, vec![r"\n"]),
            (JSON.to_owned(), 21, vec![r"\n", r#"\""#]),
            (r#"("\n") + ("\n") + ("\n")"#.to_owned(), 3, vec![r"\n"]),
            (r#"("\n") + ("\n") + ((("\n")))"#.to_owned(), 3, vec![r"\n"]),
            ("            (\"\\n\") + (\n    (\"\\n\") + (\"\\n\")\n)".to_owned(), 3, vec![r"\n"]),
            (r#""\n + \n" + """\n\n""" + "\n + \n""#.to_owned(), 4, vec![r"\n"]),
            (r#""""\n\n""" + "\n + \n" + "\n + \n""#.to_owned(), 4, vec![r"\n"]),
            (r#""\n + \n" + "\n + \n" + """\n\n""""#.to_owned(), 4, vec![r"\n"]),
            (r#""\n\n" + a + "\n""#.to_owned(), 3, vec![r"\n"]),
            (r#""\n" + "\n\n" + a"#.to_owned(), 3, vec![r"\n"]),
            (r#"a + "\n\n" + "\n\n""#.to_owned(), 4, vec![r"\n"]),
        ]
    }

    fn code_for(template: &str, i: &str) -> String {
        format!("fun test() {{\n    val i = {i}\n    val a = \"test\"\n    val value = {template}\n}}")
    }

    fn lint_max(max: i64, code: &str) -> Vec<Issue> {
        lint_with(super::provider(), &format!("maxEscapedCharacterCount: {max}"), code)
    }

    fn yaml_list(items: &[&str]) -> String {
        let quoted: Vec<String> = items.iter().map(|s| format!("'{s}'")).collect();
        format!("[{}]", quoted.join(", "))
    }

    #[test]
    fn check_violations_for_string_variable_declaration() {
        for (template, max, _) in violations() {
            assert_eq!(lint_max(max, &code_for(&template, "0")).len(), 1, "{template}");
        }
    }

    #[test]
    fn check_non_violations_for_string_variable_declaration() {
        for (template, max) in non_violations() {
            assert!(lint_max(max, &code_for(&template, "0")).is_empty(), "{template}");
        }
    }

    #[test]
    fn check_non_violations_for_string_variable_declaration_due_to_max_allowed() {
        for (template, max, _) in non_violations_due_to_max() {
            assert!(lint_max(max, &code_for(&template, "0")).is_empty(), "{template}");
        }
    }

    #[test]
    fn check_non_violations_for_string_variable_declaration_more_than_max_allowed() {
        for (template, max, _) in non_violations_due_to_max() {
            assert_eq!(lint_max(max - 1, &code_for(&template, "0")).len(), 1, "{template}");
        }
    }

    #[test]
    fn check_non_violations_for_string_variable_declaration_with_allowed_characters() {
        for (template, max, allowed) in violations().into_iter().chain(non_violations_due_to_max()) {
            let config = format!("maxEscapedCharacterCount: 0\nignoredCharacters: {}", yaml_list(&allowed));
            let findings = lint_with(super::provider(), &config, &code_for(&template, &max.to_string()));
            assert!(findings.is_empty(), "{template}");
        }
    }

    fn check(max: i64, code: &str) -> Vec<Issue> {
        lint_max(max, &trim_indent(code))
    }

    #[test]
    fn does_not_report_when_variable_contains_double_inverted_character() {
        let code = r#"
            fun test() {
                @Suppress("ObjectPropertyName")
                val `"a` = "Random string"
                val testString = "a${`"a`}"
            }
        "#;
        assert!(check(0, code).is_empty());
    }

    #[test]
    fn does_report_in_case_of_multiple_strings_with_not_a_string_concatenation_operation() {
        let code = r#"
            fun test() {
                val totalSize = "\n + \n".length + "\n + \n".length
            }
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_report_in_case_of_multiple_violations_in_multiple_expressions() {
        let code = r#"
            fun test() {
                val size1 = "\n + \n".length
                val size2 = "\n + \n".length
            }
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_report_in_case_of_string_has_operator_call_with_violations() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = !"\n\n"
        "#;
        assert_eq!(check(1, code).len(), 1);
    }

    #[test]
    fn does_report_in_case_of_string_has_function_call_with_violations() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = "\n\n".not()
        "#;
        assert_eq!(check(1, code).len(), 1);
    }

    #[test]
    fn does_not_report_in_case_of_string_has_function_call() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!"\n\n").toString() + "\n"
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_not_report_in_case_of_of_violations_in_same_parent_expression() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!"\n\n").toString() + "\n\n\n"
        "#;
        assert_eq!(check(2, code).len(), 1);
    }

    #[test]
    fn does_not_report_in_case_of_violations_with_plus_operator_in_same_parent_expression() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!"\n\n").toString() + "\n" + "\n"
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_not_report_in_case_of_violations_with_plus_operator_and_paren_at_start_in_same_parent_expression() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = ((!"\n\n").toString() + "\n") + "\n"
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_not_report_in_case_of_violations_with_plus_operator_and_paren_at_end_in_same_parent_expression() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!"\n\n").toString() + ("\n" + "\n")
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_not_report_in_case_of_violations_with_plus_operator_and_paren_at_mid_in_same_parent_expression() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!"\n\n").toString() + ("\n" + "\n") + "\n"
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_not_report_in_case_of_violations_with_plus_operator_and_paren_at_mid() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!"\n\n").toString() + ("\n" + "\n") + "\n"
        "#;
        assert_eq!(check(2, code).len(), 1);
    }

    #[test]
    fn does_report_in_case_of_function_call_in_string_concatenation_with_parenthesis() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = (!("\n\n" + "\n")).toString() + ("\n" + "\n") + "\n"
        "#;
        assert_eq!(check(2, code).len(), 2);
    }

    #[test]
    fn does_not_report_in_case_of_string_has_function_call_wrapped_in_parenthesis() {
        let code = r#"
            operator fun String.not() = true
            val totalSize = ((!"\n\n").toString()) + "\n"
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_not_report_in_case_of_string_has_get_operator_call() {
        let code = r#"
            operator fun String.get(index: Int) = this
            val totalSize = "\n\n"[0] + "\n"
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_not_report_in_case_of_string_has_get_operator_call_wrapped_in_parenthesis() {
        let code = r#"
            operator fun String.get(index: Int) = this
            val totalSize = ("\n\n"[0]) + "\n"
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_not_report_in_case_of_function_call_in_string_concatenation_has_less_violations() {
        let code = r#"
            fun test(string: String) = string
            fun test() {
                val finalString = "\n" + test("\n\n") + "\n"
            }
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_report_in_case_of_function_call_in_string_concatenation_more_violations() {
        let code = r#"
            fun test(string: String) = string
            fun test() {
                val finalString = "\n" + test("\n\n") + "\n"
            }
        "#;
        assert_eq!(check(1, code).len(), 2);
    }

    #[test]
    fn does_not_report_in_case_of_single_line_comment() {
        let code = r#"
            fun test() {
                // As in case when multiple \n \n \n it checks those
                val size1 = "\nThis rule is awesome\n"
            }
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_not_report_in_case_of_block_line_comment() {
        let code = r#"
            fun test() {
                /**
                * As in case when multiple \n \n \n it checks those
                */
                val size1 = "\nThis rule is awesome\n"
            }
        "#;
        assert!(check(2, code).is_empty());
    }

    #[test]
    fn does_report_in_case_of_annotated_string() {
        let code = r#"
            fun test() {
                @Suppress("wierd annotation with\n")
                val size1 = "This rule is awesome"
            }
        "#;
        assert_eq!(check(0, code).len(), 1);
    }

    #[test]
    fn does_not_report_in_case_of_multiline_string_in_annotation() {
        let code = r#"
            fun test() {
                @Suppress("""wierd annotation with\n""")
                val size1 = "This rule is awesome"
            }
        "#;
        assert!(check(0, code).is_empty());
    }

    #[test]
    fn does_not_report_when_replace_indent_is_used_6145() {
        let code = r#"
            fun test() {
                val x = """
                    ...
                """.replaceIndent("\t\t\t\t")
            }
        "#;
        assert!(check(0, code).is_empty());
    }

    #[test]
    fn does_not_report_when_replace_indent_is_used_but_report_other_expression_inside_it() {
        let code = r#"
            fun test() {
                val x = """
                    ...
                """.replaceIndent("\t\t\t\t".also {
                        "\t a \n"
                    }
                )
            }
        "#;
        assert_eq!(starts(&check(0, code)), [(5, 13)]);
    }

    #[test]
    fn does_not_report_when_prepend_indent_is_used_6145() {
        let code = r#"
            fun test() {
                val x = """
                    ...
                """.trimIndent()
                val usage = """
                    ...
                    ${x.prependIndent("\t\t\t\t")}
                """
            }
        "#;
        assert!(check(0, code).is_empty());
    }

    #[test]
    fn does_not_report_when_only_quotes_is_present_6145() {
        let code = r#"
            fun test() {
                val triplet = "\"\"\""
                val sextuple = "\"\"\"\"\"\""
                val quadrupleQuintuplePair = "\"\"\"\"" + "\"\"\"\"\""
            }
        "#;
        assert!(check(0, code).is_empty());
    }
}
