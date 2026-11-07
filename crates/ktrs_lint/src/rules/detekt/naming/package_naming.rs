//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/PackageNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::util::package_qualified_name;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PackageNaming",
            rule_set: "naming",
            description: "Package names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(PackageNaming {
                package_pattern: regex(meta, config, "packagePattern", r"[a-z]+(\.[a-z][A-Za-z0-9]*)*"),
                meta: meta.clone(),
            })
        },
    }
}

struct PackageNaming {
    meta: RuleMeta,
    package_pattern: JavaRegex,
}

impl Rule for PackageNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let Some(directive) = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE) else { return };
        let name = package_qualified_name(t, directive);
        if !name.is_empty() && !self.package_pattern.matches(&name) {
            ctx.report(directive, format!("Package name should match the pattern: {}", self.package_pattern.as_str()));
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/PackageNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, text_locations};

    #[test]
    fn should_use_custom_name_for_package() {
        assert!(lint_with(super::provider(), "packagePattern: '^(package_1)$'", "package package_1").is_empty());
    }

    #[test]
    fn should_find_a_uppercase_package_name() {
        let findings = lint(super::provider(), "package FOO.BAR");
        assert_eq!(text_locations(&findings), [(0, 15)]);
        assert_eq!(messages(&findings), [r"Package name should match the pattern: [a-z]+(\.[a-z][A-Za-z0-9]*)*"]);
    }

    #[test]
    fn should_find_a_upper_camel_case_package_name() {
        assert_eq!(lint(super::provider(), "package Foo.Bar").len(), 1);
    }

    #[test]
    fn should_find_a_camel_case_package_name() {
        assert_eq!(lint(super::provider(), "package fOO.bAR").len(), 1);
    }

    #[test]
    fn should_check_an_valid_package_name() {
        assert!(lint(super::provider(), "package foo.bar").is_empty());
    }
}
