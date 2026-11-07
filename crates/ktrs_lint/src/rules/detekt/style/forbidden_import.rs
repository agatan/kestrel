//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ForbiddenImport.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util_part1::{imported_fq_name, path_glob_regexes, path_glob_to_regex};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{values_with_reason, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ForbiddenImport",
            rule_set: "style",
            description: "Mark forbidden imports. A forbidden import could be an import for an unstable / experimental api \
                and hence you might want to mark it as forbidden in order to get warned about the usage.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let forbidden_imports = values_with_reason(meta, config, "forbiddenImports", &[])
                .into_iter()
                .map(|v| (path_glob_to_regex(meta, "forbiddenImports", &v.value), v.reason))
                .collect();
            let allowed_imports = path_glob_regexes(meta, config, "allowedImports", &[]);
            Box::new(ForbiddenImport { meta: meta.clone(), forbidden_imports, allowed_imports })
        },
    }
}

struct ForbiddenImport {
    meta: RuleMeta,
    forbidden_imports: Vec<(JavaRegex, Option<String>)>,
    allowed_imports: Vec<JavaRegex>,
}

impl Rule for ForbiddenImport {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        if self.forbidden_imports.is_empty() {
            return;
        }
        let t = ctx.tree;
        for &directive in ctx.nodes(IMPORT_DIRECTIVE) {
            let Some(import) = imported_fq_name(t, directive) else { continue };
            let Some((_, reason)) = self.forbidden_imports.iter().find(|(r, _)| r.matches(&import)) else { continue };
            if self.allowed_imports.iter().any(|r| r.matches(&import)) {
                continue;
            }
            let message = match reason {
                Some(reason) => format!("The import `{import}` has been forbidden: {reason}"),
                None => format!("The import `{import}` has been forbidden in the detekt config."),
            };
            ctx.report(directive, message);
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ForbiddenImportSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    fn code() -> String {
        trim_indent(
            r#"
            package foo

            import kotlin.jvm.JvmField
            import kotlin.SinceKotlin

            import com.example.R.string
            import net.example.R.dimen
            import net.example.R.dimension
            "#,
        )
    }

    fn lint_cfg(cfg: &str) -> Vec<crate::engine::Issue> {
        lint_with(super::provider(), cfg, &code())
    }

    #[test]
    fn should_report_nothing_by_default() {
        assert!(lint(super::provider(), &code()).is_empty());
    }

    #[test]
    fn should_report_nothing_when_imports_are_blank() {
        assert!(lint_cfg("forbiddenImports: ['  ']").is_empty());
    }

    #[test]
    fn should_report_nothing_when_imports_do_not_match() {
        assert!(lint_cfg("forbiddenImports: ['org.*']").is_empty());
    }

    #[test]
    fn report_kotlin_wildcard_imports() {
        let findings = lint_cfg("forbiddenImports: ['kotlin.*']");
        assert_eq!(
            messages(&findings),
            vec![
                "The import `kotlin.jvm.JvmField` has been forbidden in the detekt config.",
                "The import `kotlin.SinceKotlin` has been forbidden in the detekt config.",
            ]
        );
    }

    #[test]
    fn report_kotlin_wildcard_imports2() {
        let findings = lint_cfg("forbiddenImports:\n  - value: 'kotlin.*'\n    reason: \"I'm just joking!\"");
        assert_eq!(
            messages(&findings),
            vec![
                "The import `kotlin.jvm.JvmField` has been forbidden: I'm just joking!",
                "The import `kotlin.SinceKotlin` has been forbidden: I'm just joking!",
            ]
        );
    }

    #[test]
    fn report_kotlin_since_kotlin_when_fqdn_specified() {
        assert_eq!(lint_cfg("forbiddenImports: ['kotlin.SinceKotlin']").len(), 1);
    }

    #[test]
    fn report_multiple_configured_imports_comma_separated() {
        assert_eq!(lint_cfg("forbiddenImports: ['kotlin.SinceKotlin', 'kotlin.jvm.JvmField']").len(), 2);
    }

    #[test]
    fn report_multiple_configured_imports_in_list() {
        assert_eq!(lint_cfg("forbiddenImports:\n  - 'kotlin.SinceKotlin'\n  - 'kotlin.jvm.JvmField'").len(), 2);
    }

    #[test]
    fn reports_kotlin_since_kotlin_when_specified_with_wildcard() {
        assert_eq!(lint_cfg("forbiddenImports: ['kotlin.Since*']").len(), 1);
    }

    #[test]
    fn pre_and_post_wildcard() {
        assert_eq!(lint_cfg("forbiddenImports: ['*.R.*']").len(), 3);
    }

    #[test]
    fn do_not_report_substring_of_fqdn() {
        assert_eq!(lint_cfg("forbiddenImports: ['net.example.R.dimen']").len(), 1);
    }

    #[test]
    fn should_report_import_that_is_not_explicitly_allowed() {
        let findings = lint_cfg("forbiddenImports: ['net.example.*']\nallowedImports: ['net.example.R.dimension']");
        assert_eq!(messages(&findings), vec!["The import `net.example.R.dimen` has been forbidden in the detekt config."]);
    }
}
