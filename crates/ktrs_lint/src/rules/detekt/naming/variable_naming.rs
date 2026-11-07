//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/VariableNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{is_containing_excluded_class_or_object, name_range};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "VariableNaming",
            rule_set: "naming",
            description: "Variable names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(VariableNaming {
                variable_pattern: regex(meta, config, "variablePattern", "[a-z][A-Za-z0-9]*"),
                private_variable_pattern: regex(meta, config, "privateVariablePattern", "(_)?[a-z][A-Za-z0-9]*"),
                exclude_class_pattern: regex(meta, config, "excludeClassPattern", "$^"),
                meta: meta.clone(),
            })
        },
    }
}

struct VariableNaming {
    meta: RuleMeta,
    variable_pattern: JavaRegex,
    private_variable_pattern: JavaRegex,
    exclude_class_pattern: JavaRegex,
}

impl Rule for VariableNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            // `isPropertyTopLevelOrInCompanion()`: unnamed, top level, or inside any object.
            let Some(name) = t.name(property) else { continue };
            if t.is_top_level(property) || t.strict_parent_of_kinds(property, &[OBJECT_DECLARATION]).is_some() {
                continue;
            }
            if t.name_text(property) == Some("_")
                || is_containing_excluded_class_or_object(t, property, &self.exclude_class_pattern)
                || t.is_override(property)
            {
                continue;
            }
            let (pattern, message) = if t.is_private(property) {
                (&self.private_variable_pattern, "Private variable names should match the pattern")
            } else {
                (&self.variable_pattern, "Variable names should match the pattern")
            };
            if !pattern.matches(name) {
                let (start, end) = name_range(t, property);
                ctx.report_range(property, start, end, format!("{message}: {}", pattern.as_str()));
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/VariableNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, trim_indent};

    const EXCLUDE_CLASS_PATTERN_VARIABLE_REGEX_CODE: &str = r#"
        class Bar {
            val MYVar = 3
        }

        object Foo {
            val MYVar = 3
        }
    "#;

    #[test]
    #[should_panic(expected = "invalid configuration for naming>VariableNaming>excludeClassPattern")]
    fn exclude_class_pattern_cases_should_fail_with_invalid_regex_variable_naming() {
        let code = trim_indent(EXCLUDE_CLASS_PATTERN_VARIABLE_REGEX_CODE);
        lint_with(super::provider(), "excludeClassPattern: '*Foo'", &code);
    }

    #[test]
    fn should_exclude_classes_from_variable_naming() {
        let code = trim_indent(EXCLUDE_CLASS_PATTERN_VARIABLE_REGEX_CODE);
        assert!(lint_with(super::provider(), "excludeClassPattern: 'Foo|Bar'", &code).is_empty());
    }

    #[test]
    fn should_detect_all_positive_cases() {
        let code = trim_indent(
            r#"
            class C {
                private val _FIELD = 5
                val FIELD get() = _FIELD
                val camel_Case_Property = 5
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(starts(&findings), [(2, 17), (3, 9), (4, 9)]);
        assert_eq!(
            messages(&findings),
            [
                "Private variable names should match the pattern: (_)?[a-z][A-Za-z0-9]*",
                "Variable names should match the pattern: [a-z][A-Za-z0-9]*",
                "Variable names should match the pattern: [a-z][A-Za-z0-9]*",
            ]
        );
    }

    #[test]
    fn checks_all_negative_cases() {
        let code = trim_indent(
            r#"
            class C {
                private val _field = 5
                val field get() = _field
                val camelCaseProperty = 5
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_flag_overridden_member_properties() {
        let code = trim_indent(
            r#"
            class C : I {
                override val SHOULD_NOT_BE_FLAGGED = "banana"
            }
            interface I : I2 {
                override val SHOULD_NOT_BE_FLAGGED: String
            }
            interface I2 {
                @Suppress("VariableNaming") val SHOULD_NOT_BE_FLAGGED: String
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_flag_lambda_fun_arguments() {
        let code = trim_indent(
            r#"
            fun foo() {
                listOf<Pair<Int, Int>>().flatMap { (left, right) -> listOf(left, right) }
            }
            fun bar() {
                listOf<Pair<Int, Int>>().flatMap { (right, _) -> listOf(right) }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_detect_any() {
        let code = trim_indent(
            r#"
            data class D(val i: Int, val j: Int)
            fun doStuff() {
                val (_, HOLY_GRAIL) = D(5, 4)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_flag_a_local_property_named_with_a_single_underscore() {
        let code = trim_indent(
            r#"
            fun foo() {
                val _ = 1
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_flag_a_backtick_escaped_underscore_local_property() {
        let code = trim_indent(
            r#"
            fun foo() {
                val `_` = 1
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }
}
