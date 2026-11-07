//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/ConstructorParameterNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{is_containing_excluded_class_or_object, owner_function};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ConstructorParameterNaming",
            rule_set: "naming",
            description: "Constructor parameter names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ConstructorParameterNaming {
                parameter_pattern: regex(meta, config, "parameterPattern", "[a-z][A-Za-z0-9]*"),
                private_parameter_pattern: regex(meta, config, "privateParameterPattern", "[a-z][A-Za-z0-9]*"),
                exclude_class_pattern: regex(meta, config, "excludeClassPattern", "$^"),
                meta: meta.clone(),
            })
        },
    }
}

struct ConstructorParameterNaming {
    meta: RuleMeta,
    parameter_pattern: JavaRegex,
    private_parameter_pattern: JavaRegex,
    exclude_class_pattern: JavaRegex,
}

impl Rule for ConstructorParameterNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &parameter in ctx.nodes(VALUE_PARAMETER) {
            let is_constructor = owner_function(t, parameter).is_some_and(|o| matches!(t.kind(o), PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR));
            if !is_constructor || is_containing_excluded_class_or_object(t, parameter, &self.exclude_class_pattern) || t.is_override(parameter) {
                continue;
            }
            let Some(name) = t.name(parameter) else { continue };
            let (pattern, message) = if t.is_private(parameter) {
                (&self.private_parameter_pattern, "Constructor private parameter names should match the pattern")
            } else {
                (&self.parameter_pattern, "Constructor parameter names should match the pattern")
            };
            if !pattern.matches(name) {
                ctx.report(parameter, format!("{message}: {}", pattern.as_str()));
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/ConstructorParameterNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, text_locations, trim_indent};

    #[test]
    fn should_detect_no_violations() {
        let code = trim_indent(
            r#"
            class C(val param: String, private val privateParam: String)

            class D {
                constructor(param: String) {}
                constructor(param: String, privateParam: String) {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_find_some_violations() {
        let code = trim_indent(
            r#"
            class C(val PARAM: String, private val PRIVATE_PARAM: String)

            class D {
                constructor(PARAM: String) {}
                constructor(PARAM: String, PRIVATE_PARAM: String) {}
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(findings.len(), 5);
        assert_eq!(messages(&findings)[1], "Constructor private parameter names should match the pattern: [a-z][A-Za-z0-9]*");
    }

    #[test]
    fn should_find_a_violation_in_the_correct_text_location() {
        let findings = lint(super::provider(), "class C(val PARAM: String)");
        assert_eq!(text_locations(&findings), [(8, 25)]);
        assert_eq!(messages(&findings), ["Constructor parameter names should match the pattern: [a-z][A-Za-z0-9]*"]);
    }

    #[test]
    fn should_not_complain_about_override() {
        let code = trim_indent(
            r#"
            class C(override val PARAM: String) : I

            interface I { val PARAM: String }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn with_backticks_should_not_complain_about_public_param_name_5531() {
        assert!(lint(super::provider(), "class Foo(val `is`: Boolean)").is_empty());
    }

    #[test]
    fn with_backticks_should_not_complain_about_private_param_name() {
        assert!(lint(super::provider(), "class Foo(private val `is`: Boolean)").is_empty());
    }

    #[test]
    fn with_backticks_should_complain_about_param_name_with_violation() {
        assert_eq!(starts(&lint(super::provider(), "class Foo(private val `PARAM_NAME`: Boolean)")), [(1, 11)]);
    }

    #[test]
    fn with_backticks_should_not_complain_about_param_in_secondary_constructor() {
        let code = trim_indent(
            r#"
            @JvmInline
            value class A1 constructor(val `is`: Boolean) {
                constructor(`is`: Boolean, `when`: Boolean): this(`is`)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn excludes_classes_matching_exclude_class_pattern() {
        assert!(lint_with(super::provider(), "excludeClassPattern: 'Excluded'", "class Excluded(val PARAM: Int)").is_empty());
    }
}
