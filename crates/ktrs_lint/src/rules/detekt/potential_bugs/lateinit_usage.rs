//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/LateinitUsage.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "LateinitUsage",
            rule_set: "potential-bugs",
            description: "Usage of `lateinit` detected. Using `lateinit` for property initialization \
                is error prone, try using constructor injection or delegation.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(LateinitUsage { meta: meta.clone(), ignore_on_classes_pattern: regex(meta, config, "ignoreOnClassesPattern", "") })
        },
    }
}

struct LateinitUsage {
    meta: RuleMeta,
    ignore_on_classes_pattern: JavaRegex,
}

impl Rule for LateinitUsage {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            if !t.has_modifier(property, LATEINIT_KEYWORD) {
                continue;
            }
            // `containingClass()`: the closest enclosing `KtClass` (classes, interfaces, enum
            // entries; not objects).
            let ignored = t
                .strict_parent_of_kinds(property, &[CLASS, ENUM_ENTRY])
                .and_then(|c| t.name(c))
                .is_some_and(|n| self.ignore_on_classes_pattern.matches(n));
            if !ignored {
                ctx.report(property, "Usages of lateinit should be avoided.");
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/LateinitUsageSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    fn code() -> String {
        trim_indent(
            r#"
            import kotlin.SinceKotlin

            class SomeRandomTest {
                lateinit var v1: String
                @SinceKotlin("1.0.0") private lateinit var v2: String
            }
            "#,
        )
    }

    #[test]
    fn should_report_lateinit_usages() {
        assert_eq!(lint(super::provider(), &code()).len(), 2);
    }

    #[test]
    fn should_report_lateinit_properties_when_ignore_on_classes_pattern_does_not_match() {
        assert_eq!(lint_with(super::provider(), r"ignoreOnClassesPattern: '[\w]+Test1234'", &code()).len(), 2);
    }

    #[test]
    fn should_not_report_lateinit_properties_when_ignore_on_classes_pattern_does_match() {
        assert!(lint_with(super::provider(), r"ignoreOnClassesPattern: '[\w]+Test'", &code()).is_empty());
    }

    #[test]
    #[should_panic(expected = "invalid regex")]
    fn should_fail_when_enabled_with_faulty_regex_pattern() {
        lint_with(super::provider(), "ignoreOnClassesPattern: '*Test'", &code());
    }
}
