//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/ForbiddenClassName.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{class_or_object_name, name_range};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{invalid_config, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ForbiddenClassName",
            rule_set: "naming",
            description: "Forbidden class name as per configuration detected.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let forbidden_name = config
                .str_list_or("forbiddenName", &[])
                .iter()
                .map(|p| {
                    let pattern = path_glob_to_regex(p);
                    JavaRegex::new(&pattern).unwrap_or_else(|e| invalid_config(meta, "forbiddenName", format!("invalid pattern {p:?}: {e}")))
                })
                .collect();
            Box::new(ForbiddenClassName { meta: meta.clone(), forbidden_name })
        },
    }
}

struct ForbiddenClassName {
    meta: RuleMeta,
    forbidden_name: Vec<JavaRegex>,
}

/// detekt-psi-utils `String.pathGlobToRegex()`: `.` is escaped, `*` → `.*`, `?` → `.`.
fn path_glob_to_regex(glob: &str) -> String {
    glob.replace('.', "\\.").replace('*', ".*").replace('?', ".")
}

impl Rule for ForbiddenClassName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        if self.forbidden_name.is_empty() {
            return;
        }
        let t = ctx.tree;
        // `visitClassOrObject` also visits enum entries (`KtEnumEntry` is a `KtClass`).
        for kind in [CLASS, OBJECT_DECLARATION, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                let Some(name) = class_or_object_name(t, class) else { continue };
                let forbidden: Vec<&str> = self.forbidden_name.iter().filter(|r| r.matches(name)).map(JavaRegex::as_str).collect();
                if forbidden.is_empty() {
                    continue;
                }
                let (start, end) = name_range(t, class);
                ctx.report_range(class, start, end, format!("Class name {name} is forbidden as it matches: {}", forbidden.join(", ")));
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/ForbiddenClassNameSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    #[test]
    fn should_report_classes_with_exactly_matching_forbidden_names() {
        let code = trim_indent(
            r#"
            class Manager {} // violation
            class Provider {} // violation
            class Holder
            "#,
        );
        assert_eq!(lint_with(super::provider(), "forbiddenName: ['Manager', 'Provider']", &code).len(), 2);
    }

    #[test]
    fn should_treat_patterns_as_case_sensitive() {
        let code = trim_indent(
            r#"
            class Manager {} // allowed, since it doesn't match the rule's capitalization
            class Provider {} // violation
            class Holder
            "#,
        );
        let findings = lint_with(super::provider(), "forbiddenName: ['manager', 'Provider']", &code);
        assert_eq!(messages(&findings), ["Class name Provider is forbidden as it matches: Provider"]);
    }

    #[test]
    fn should_report_a_class_that_starts_with_a_forbidden_name() {
        assert_eq!(lint_with(super::provider(), "forbiddenName: ['Test*']", "class TestProvider {}").len(), 1);
    }

    #[test]
    fn should_report_classes_with_forbidden_names_using_config_string_using_wildcards() {
        let code = trim_indent(
            r#"
            class TestManagerUtil {} // violation
            class Provider {} // violation
            class TestHolderUtil
            "#,
        );
        assert_eq!(lint_with(super::provider(), "forbiddenName: ['*Manager*', '*Provider*']", &code).len(), 2);
    }

    #[test]
    fn should_report_all_forbidden_names_in_message() {
        let findings = lint_with(super::provider(), "forbiddenName: ['Test*', '*Manager', 'Provider']", "class TestManager {}");
        assert_eq!(messages(&findings), ["Class name TestManager is forbidden as it matches: Test.*, .*Manager"]);
    }

    #[test]
    fn does_not_treat_pattern_as_a_substring() {
        assert!(lint_with(super::provider(), "forbiddenName: ['Manager']", "class TestManagerUtil {}").is_empty());
    }
}
