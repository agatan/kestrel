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
            let detekt1 = crate::detekt1::emulates_1x(config)
                .then(|| config.str_list_or("forbiddenName", &[]).iter().map(|n| { let n = n.strip_prefix('*').unwrap_or(n); n.strip_suffix('*').unwrap_or(n).to_owned() }).collect());
            Box::new(ForbiddenClassName { meta: meta.clone(), forbidden_name, detekt1 })
        },
    }
}

struct ForbiddenClassName {
    meta: RuleMeta,
    forbidden_name: Vec<JavaRegex>,
    /// detekt 1.23.8: `forbiddenName` entries without a leading and trailing `*` that the name
    /// contains, ignoring case (`ForbiddenClassName` of 1.23.8; 2.0 matches globs).
    detekt1: Option<Vec<String>>,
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
        for kind in [CLASS, OBJECT_DECLARATION] {
            for &class in ctx.nodes(kind) {
                if !super::util::visited_without_super(t, class) {
                    continue;
                }
                let Some(name) = class_or_object_name(t, class) else { continue };
                let (forbidden, verb): (Vec<&str>, &str) = match &self.detekt1 {
                    Some(parts) => (parts.iter().filter(|p| name.to_lowercase().contains(&p.to_lowercase())).map(String::as_str).collect(), "contains"),
                    None => (self.forbidden_name.iter().filter(|r| r.matches(name)).map(JavaRegex::as_str).collect(), "matches"),
                };
                if forbidden.is_empty() {
                    continue;
                }
                let (start, end) = name_range(t, class);
                ctx.report_range(class, start, end, format!("Class name {name} is forbidden as it {verb}: {}", forbidden.join(", ")));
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

    /// detekt-cli 1.23.8 with `forbiddenName: ["_", "*top"]` reports `bad_Top` (`_, top`) and
    /// `local_Class` (`_`), not the declarations inside classes (the visitor does not descend).
    #[test]
    fn detekt1_forbids_contained_names() {
        let code = "class Outer {\n    class nested_Class\n}\n\nclass bad_Top\n\nfun f() {\n    class local_Class\n    println(local_Class())\n}\n";
        let issues = crate::rules::detekt::test_util::lint_1x(super::provider(), "forbiddenName: ['_', '*top']", code);
        assert_eq!(
            crate::rules::detekt::test_util::messages(&issues),
            ["Class name bad_Top is forbidden as it contains: _, top", "Class name local_Class is forbidden as it contains: _"]
        );
    }
}

