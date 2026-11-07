//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/FunctionNameMaxLength.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{kotlin_length, name_range};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DEFAULT_MAXIMUM_FUNCTION_NAME_LENGTH: i64 = 30;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionNameMaxLength",
            rule_set: "naming",
            description: "Function names should not be longer than the maximum set in detekt's configuration.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionNameMaxLength {
                meta: meta.clone(),
                maximum_function_name_length: config.int_or("maximumFunctionNameLength", DEFAULT_MAXIMUM_FUNCTION_NAME_LENGTH),
            })
        },
    }
}

struct FunctionNameMaxLength {
    meta: RuleMeta,
    maximum_function_name_length: i64,
}

impl Rule for FunctionNameMaxLength {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            if t.is_override(function) || t.has_modifier(function, OPERATOR_KEYWORD) {
                continue;
            }
            let Some(name) = t.name(function) else { continue };
            if kotlin_length(name) as i64 > self.maximum_function_name_length {
                let (start, end) = name_range(t, function);
                let message = format!("Function names should be at most {} characters long.", self.maximum_function_name_length);
                ctx.report_range(function, start, end, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/FunctionNameMaxLengthSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    #[test]
    fn should_report_a_function_name_that_is_too_long_base_on_config() {
        let findings = lint_with(super::provider(), "maximumFunctionNameLength: 10", "fun thisFunctionLongName() = 3");
        assert_eq!(messages(&findings), ["Function names should be at most 10 characters long."]);
    }

    #[test]
    fn should_not_report_an_overridden_function_name_that_is_too_long() {
        let code = trim_indent(
            r#"
            class C : I {
                override fun thisFunctionIsWayTooLongButStillShouldNotBeReportedByDefault() {}
            }
            interface I { @Suppress("FunctionNameMaxLength") fun thisFunctionIsWayTooLongButStillShouldNotBeReportedByDefault() }
            "#,
        );
        assert!(lint_with(super::provider(), "maximumFunctionNameLength: 10", &code).is_empty());
    }

    #[test]
    fn should_report_a_function_name_that_is_too_long() {
        assert_eq!(lint(super::provider(), "fun thisFunctionIsDefinitelyWayTooLongAndShouldBeMuchShorter() = 3").len(), 1);
    }

    #[test]
    fn should_not_report_a_function_name_that_is_okay() {
        assert!(lint(super::provider(), "fun three() = 3").is_empty());
    }

    #[test]
    fn should_not_report_an_operator_function() {
        let code = trim_indent(
            r#"
            data class Point2D(var x: Int = 0, var y: Int = 0) {
                operator fun plusAssign(another: Point2D) {
                    x += another.x
                    y += another.y
                }
            }
            "#,
        );
        assert!(lint_with(super::provider(), "maximumFunctionNameLength: 5", &code).is_empty());
    }
}
