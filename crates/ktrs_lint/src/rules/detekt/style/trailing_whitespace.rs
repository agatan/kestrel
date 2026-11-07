//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/TrailingWhitespace.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::NodeId;

use super::util_part1::{kotlin_lines, kt_elements_in_parents};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TrailingWhitespace",
            rule_set: "style",
            description: "Whitespaces at the end of a line are unnecessary and can be removed.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(TrailingWhitespace { meta: meta.clone() }),
    }
}

struct TrailingWhitespace {
    meta: RuleMeta,
}

impl Rule for TrailingWhitespace {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for (index, (line_start, line)) in kotlin_lines(ctx.text()).enumerate() {
            let trailing = line.len() - line.trim_end_matches([' ', '\t']).len();
            if trailing == 0 {
                continue;
            }
            let line_end = line_start + line.len() as u32;
            // detekt looks up the element starting at the line *end* (findKtElementInParents(file,
            // lineEndOffset, line)); kept as is for compatibility.
            let element = kt_elements_in_parents(t, line_end, line.len() as u32).into_iter().next();
            // `Psi::` explicitly: SyntaxTree has an inherent ktlint `is_part_of_string` with other semantics.
            if element.is_none_or(|e| !Psi::is_part_of_string(t, e)) {
                let start = line_end - trailing as u32;
                ctx.report_range(NodeId::ROOT, start, line_end, format!("Line {} ends with a whitespace.", index + 1));
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/TrailingWhitespaceSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, text_locations, trim_indent};

    #[test]
    fn reports_a_line_just_with_a_whitespace() {
        let findings = lint(super::provider(), " ");
        assert_eq!(text_locations(&findings), vec![(0, 1)]);
        assert_eq!(messages(&findings), vec!["Line 1 ends with a whitespace."]);
    }

    #[test]
    fn reports_a_commented_line_with_a_whitespace_at_the_end() {
        assert_eq!(text_locations(&lint(super::provider(), "// A comment ")), vec![(12, 13)]);
    }

    #[test]
    fn reports_a_class_declaration_with_a_whitespace_at_the_end() {
        assert_eq!(text_locations(&lint(super::provider(), "  class TrailingWhitespacePositive { \n  }")), vec![(36, 37)]);
    }

    #[test]
    fn reports_a_print_statement_with_a_tab_at_the_end() {
        assert_eq!(text_locations(&lint(super::provider(), "fun test() {\n\t\tprintln(\"A message\")\t\n}")), vec![(35, 36)]);
    }

    #[test]
    fn does_not_report_a_class_and_function_declaration_with_no_whitespaces_at_the_end() {
        let code = trim_indent(
            r#"
            class C {

                fun f() {
                    println("A message")
                    println("Another message") ;
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_an_indentation_inside_multi_line_strings() {
        let code = trim_indent(
            "
            val multiLineStringWithIndents = \"\"\"
                Should ignore indent on the next line

                Should ignore indent on the previous line
            \"\"\"
            ",
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
