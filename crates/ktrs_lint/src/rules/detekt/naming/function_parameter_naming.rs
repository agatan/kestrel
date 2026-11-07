//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/FunctionParameterNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{is_containing_excluded_class, owner_function};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionParameterNaming",
            rule_set: "naming",
            description: "Function parameter names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionParameterNaming {
                parameter_pattern: regex(meta, config, "parameterPattern", "[a-z][A-Za-z0-9]*"),
                exclude_class_pattern: regex(meta, config, "excludeClassPattern", "$^"),
                meta: meta.clone(),
            })
        },
    }
}

struct FunctionParameterNaming {
    meta: RuleMeta,
    parameter_pattern: JavaRegex,
    exclude_class_pattern: JavaRegex,
}

impl Rule for FunctionParameterNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &parameter in ctx.nodes(VALUE_PARAMETER) {
            // Only named parameters of named (or anonymous) functions that are not overrides.
            let Some(name) = t.name(parameter) else { continue };
            let Some(function) = owner_function(t, parameter).filter(|o| t.kind(*o) == FUN) else { continue };
            if is_containing_excluded_class(t, parameter, &self.exclude_class_pattern) || t.is_override(function) {
                continue;
            }
            if !self.parameter_pattern.matches(name) {
                let message = format!("Function parameter names should match the pattern: {}", self.parameter_pattern.as_str());
                ctx.report(parameter, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/FunctionParameterNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    #[test]
    fn parameters_in_a_function_of_a_class_should_detect_no_violations() {
        let code = trim_indent(
            r#"
            class C {
                fun someStuff(param: String) {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn parameters_in_a_function_of_a_class_should_not_detect_violations_in_overridden_function() {
        let code = trim_indent(
            r#"
            class C : I {
                override fun someStuff(`object`: String) {}
            }
            interface I { fun someStuff(@Suppress("FunctionParameterNaming") `object`: String) }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn parameters_in_a_function_of_a_class_should_find_some_violations() {
        let code = trim_indent(
            r#"
            class C {
                fun someStuff(PARAM: String) {}
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(messages(&findings), ["Function parameter names should match the pattern: [a-z][A-Za-z0-9]*"]);
    }

    #[test]
    fn parameters_in_a_function_of_an_excluded_class_should_not_detect_function_parameter() {
        let code = trim_indent(
            r#"
            class Excluded {
                fun f(PARAM: Int) {}
            }
            "#,
        );
        assert!(lint_with(super::provider(), "excludeClassPattern: 'Excluded'", &code).is_empty());
    }

    #[test]
    fn parameters_in_a_function_of_an_excluded_class_should_not_detect_constructor_parameter() {
        assert!(lint_with(super::provider(), "excludeClassPattern: 'Excluded'", "class Excluded(val PARAM: Int) {}").is_empty());
    }
}
