//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ForbiddenSuppress.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ForbiddenSuppress",
            rule_set: "style",
            description: "Suppressing a rule which is forbidden in current configuration.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(ForbiddenSuppress { meta: meta.clone(), rules: config.str_list_or("rules", &[]) }),
    }
}

struct ForbiddenSuppress {
    meta: RuleMeta,
    rules: Vec<String>,
}

impl Rule for ForbiddenSuppress {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        if self.rules.is_empty() {
            return;
        }
        let t = ctx.tree;
        for &entry in ctx.nodes(ANNOTATION_ENTRY) {
            if !matches!(t.annotation_short_name(entry), Some("Suppress" | "SuppressWarnings")) {
                continue;
            }
            let Some(args) = t.first_child_of_kind(entry, VALUE_ARGUMENT_LIST) else { continue };
            // The text of the first literal string entry of each argument.
            let forbidden: Vec<&str> = t
                .children_of_kind(args, VALUE_ARGUMENT)
                .filter_map(|arg| t.descendants(arg).find(|d| t.kind(*d) == LITERAL_STRING_TEMPLATE_ENTRY).map(|l| t.node_text(l)))
                .filter(|text| *text != "ForbiddenSuppress" && self.rules.iter().any(|r| r == text))
                .collect();
            if forbidden.is_empty() {
                continue;
            }
            let noun = if forbidden.len() > 1 { "rules " } else { "rule " };
            let list = forbidden.iter().map(|r| format!("\"{r}\"")).collect::<Vec<_>>().join(", ");
            ctx.report(entry, format!("Cannot @Suppress {noun}{list} due to the current configuration."));
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ForbiddenSuppressSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, starts, trim_indent};

    const A_RULE: &str = "rules: ['ARule']";
    const MSG_A: &str = "Cannot @Suppress rule \"ARule\" due to the current configuration.";

    fn check(cfg: &str, code: &str) -> Vec<crate::engine::Issue> {
        lint_with(super::provider(), cfg, &trim_indent(code))
    }

    #[test]
    fn supports_java_suppress_annotations() {
        let f = check(A_RULE, "package config\n\n@SuppressWarnings(\"ARule\")\nclass Foo");
        assert_eq!(starts(&f), vec![(3, 1)]);
        assert_eq!(messages(&f), vec![MSG_A]);
    }

    #[test]
    fn reports_file_level_suppression_of_forbidden_rule() {
        let f = check(A_RULE, "@file:Suppress(\"ARule\")\npackage config");
        assert_eq!(starts(&f), vec![(1, 1)]);
        assert_eq!(messages(&f), vec![MSG_A]);
    }

    #[test]
    fn reports_top_level_suppression_of_forbidden_rule() {
        let f = check(A_RULE, "package config\n\n@Suppress(\"ARule\")\nfun foo() { }");
        assert_eq!(starts(&f), vec![(3, 1)]);
        assert_eq!(messages(&f), vec![MSG_A]);
    }

    #[test]
    fn reports_line_level_suppression_of_forbidden_rule() {
        let f = check(A_RULE, "package config\n\nfun foo() {\n    @Suppress(\"ARule\")\n    println(\"bar\")\n}");
        assert_eq!(starts(&f), vec![(4, 5)]);
        assert_eq!(messages(&f), vec![MSG_A]);
    }

    #[test]
    fn doesnt_report_non_forbidden_rule() {
        assert!(check(A_RULE, "package config\n\n@Suppress(\"UNCHECKED_CAST\")\nfun foo() { }").is_empty());
    }

    #[test]
    fn does_not_include_non_forbidden_rule_in_report() {
        let f = check(A_RULE, "package config\n\n@Suppress(\"UNCHECKED_CAST\", \"ARule\")\nfun foo() { }");
        assert_eq!(messages(&f), vec![MSG_A]);
    }

    #[test]
    fn runs_and_does_not_report_suppress_without_rules() {
        assert!(check(A_RULE, "@file:Suppress()\npackage config\n\n@Suppress\nfun foo() { }").is_empty());
    }

    #[test]
    fn multiple_reports_suppression_of_both_forbidden_rules() {
        let f = check("rules: ['ARule', 'BRule']", "@file:Suppress(\"ARule\", \"BRule\")\npackage config");
        assert_eq!(starts(&f), vec![(1, 1)]);
        assert_eq!(messages(&f), vec!["Cannot @Suppress rules \"ARule\", \"BRule\" due to the current configuration."]);
    }

    #[test]
    fn multiple_reports_method_level_suppression_of_one_of_two_forbidden_rules() {
        let f = check("rules: ['ARule', 'BRule']", "package config\n\n@Suppress(\"BRule\")\nfun foo() { }");
        assert_eq!(starts(&f), vec![(3, 1)]);
        assert_eq!(messages(&f), vec!["Cannot @Suppress rule \"BRule\" due to the current configuration."]);
    }

    #[test]
    fn self_does_not_catch_self_suppression() {
        assert!(check("rules: ['ForbiddenSuppress', 'ARule']", "package config\n@Suppress(\"ForbiddenSuppress\")\nclass Foo").is_empty());
    }

    #[test]
    fn self_cannot_be_suppressed() {
        assert_eq!(check("rules: ['ForbiddenSuppress', 'ARule']", "package config\n@Suppress(\"ForbiddenSuppress\", \"ARule\")\nclass Foo").len(), 1);
    }

    #[test]
    fn will_not_report_issues_with_no_forbidden_rules_defined() {
        assert!(check("", "@file:Suppress(\"ARule\")\npackage config").is_empty());
    }
}
