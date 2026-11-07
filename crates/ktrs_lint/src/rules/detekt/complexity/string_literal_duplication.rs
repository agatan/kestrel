//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/StringLiteralDuplication.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use std::collections::HashMap;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StringLiteralDuplication",
            rule_set: "complexity",
            description: "Multiple occurrences of the same string literal within a single file detected. Prefer extracting the string literal into a property or constant.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(StringLiteralDuplication {
                meta: meta.clone(),
                allowed_duplications: config.int_or("allowedDuplications", 2),
                ignore_annotation: config.bool_or("ignoreAnnotation", true),
                allowed_with_length_less_than: config.int_or("allowedWithLengthLessThan", 5),
                ignore_strings_regex: regex(meta, config, "ignoreStringsRegex", "$^"),
            })
        },
    }
}

struct StringLiteralDuplication {
    meta: RuleMeta,
    allowed_duplications: i64,
    ignore_annotation: bool,
    allowed_with_length_less_than: i64,
    ignore_strings_regex: JavaRegex,
}

/// `KtStringTemplateExpression.plainContent`: the text between the quotes (an unterminated
/// string has no closing quote).
fn plain_content(t: &SyntaxTree, template: NodeId) -> &str {
    let n = t.node(template);
    let start = t.first_child(template).map_or(n.start, |q| t.node(q).end);
    let end = match t.last_child(template) {
        Some(q) if t.kind(q) == CLOSING_QUOTE => t.node(q).start,
        _ => n.end,
    };
    &t.text()[start as usize..end.max(start) as usize]
}

impl Rule for StringLiteralDuplication {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // literal -> (count, first occurrence)
        let mut literals: HashMap<&str, (i64, NodeId)> = HashMap::new();
        for &template in ctx.nodes(STRING_TEMPLATE) {
            // `visitStringTemplateExpression` does not call `super`: templates nested in another
            // template's entries are never visited.
            if t.ancestor_of_kind(template, STRING_TEMPLATE).is_some() {
                continue;
            }
            let text = plain_content(t, template);
            let ignored = (self.ignore_annotation && t.ancestor_of_kind(template, ANNOTATION_ENTRY).is_some())
                || (text.encode_utf16().count() as i64) < self.allowed_with_length_less_than
                || self.ignore_strings_regex.matches(text);
            if !ignored {
                literals.entry(text).or_insert((0, template)).0 += 1;
            }
        }
        for (count, first) in literals.into_values() {
            if count > self.allowed_duplications {
                // detekt also attaches the other occurrences as references, which ktrs findings
                // do not model.
                ctx.report(first, self.meta.description);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/StringLiteralDuplicationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    const DEFAULT: &str = "allowedDuplications: 2";

    fn count(config: &str, code: &str) -> usize {
        lint_with(super::provider(), config, &trim_indent(code)).len()
    }

    const DUPLICATION: &str = r#"
        class Duplication {
            var s1 = "lorem"
            fun f(s: String = "lorem") {
                s1.equals("lorem")
            }
        }
    "#;

    #[test]
    fn reports_3_equal_hardcoded_strings() {
        assert_eq!(count(DEFAULT, DUPLICATION), 1);
    }

    #[test]
    fn does_not_report_2_equal_hardcoded_strings() {
        assert_eq!(count(DEFAULT, r#"val str = "lorem" + "lorem" + "ipsum""#), 0);
    }

    const ANNOTATIONS: &str = r#"
        @Suppress("unused")
        class A
        @Suppress("unused")
        class B
        @Suppress("unused")
        class C
    "#;

    #[test]
    fn does_not_report_strings_in_annotations() {
        assert_eq!(count(DEFAULT, ANNOTATIONS), 0);
    }

    #[test]
    fn reports_strings_in_annotations_according_to_config() {
        assert_eq!(count("ignoreAnnotation: false\nallowedDuplications: 2", ANNOTATIONS), 1);
    }

    const SHORT: &str = r#"val str = "amet" + "amet" + "amet""#;

    #[test]
    fn does_not_report_strings_with_4_characters() {
        assert_eq!(count(DEFAULT, SHORT), 0);
    }

    #[test]
    fn reports_string_with_4_characters() {
        assert_eq!(count("allowedWithLengthLessThan: 0\nallowedDuplications: 2", SHORT), 1);
    }

    #[test]
    fn allowed_with_length_less_than_configured_reports_string_with_4_characters() {
        assert_eq!(count("allowedWithLengthLessThan: 4", SHORT), 1);
    }

    #[test]
    fn does_not_report_string_with_4_characters_with_allow_string_with_length_4() {
        assert_eq!(count("allowedWithLengthLessThan: 5", SHORT), 0);
    }

    const REGEX_TESTING_CODE: &str = r#"
        val str1 = "lorem" + "lorem" + "lorem"
        val str2 = "ipsum" + "ipsum" + "ipsum"
    "#;

    #[test]
    fn does_not_report_lorem_or_ipsum_according_to_config_in_regex() {
        assert_eq!(count("ignoreStringsRegex: '(lorem|ipsum)'", REGEX_TESTING_CODE), 0);
    }

    #[test]
    #[should_panic(expected = "ignoreStringsRegex")]
    fn should_fail_with_invalid_regex() {
        count("ignoreStringsRegex: '*lorem'", REGEX_TESTING_CODE);
    }

    // `reports 3 locations for 'lorem'`: ktrs findings carry no references; the main location
    // is the first occurrence.
    #[test]
    fn reports_3_locations_for_lorem() {
        let code = trim_indent(DUPLICATION);
        let findings = lint_with(super::provider(), DEFAULT, &code);
        assert_eq!(crate::rules::detekt::test_util::starts(&findings), vec![(2, 14)]);
    }

    #[test]
    fn does_not_report_duplicated_parts_in_multiline_strings() {
        let code = r#"
            // does not report because it treats the multiline string parts as one string
            val str = """
                |
                |
                |
                """
        "#;
        assert_eq!(count(DEFAULT, code), 0);
    }

    #[test]
    fn should_suppress_string_literal_duplication_on_class_level() {
        let code = r#"
            @Suppress("StringLiteralDuplication")
            class Duplication {
                var s1 = "lorem"
                fun f(s: String = "lorem") {
                    s1 == "lorem"
                }
            }
        "#;
        assert!(lint(super::provider(), &trim_indent(code)).is_empty());
    }
}
