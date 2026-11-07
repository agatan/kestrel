//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/FunctionNameMinLength.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{kotlin_length, name_range};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionNameMinLength",
            rule_set: "naming",
            description: "Function names should not be shorter than the minimum set in detekt's configuration.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionNameMinLength { meta: meta.clone(), minimum_function_name_length: config.int_or("minimumFunctionNameLength", 3) })
        },
    }
}

struct FunctionNameMinLength {
    meta: RuleMeta,
    minimum_function_name_length: i64,
}

impl Rule for FunctionNameMinLength {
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
            if (kotlin_length(name) as i64) < self.minimum_function_name_length {
                let (start, end) = name_range(t, function);
                let message = format!("Function names should be at least {} characters long.", self.minimum_function_name_length);
                ctx.report_range(function, start, end, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/FunctionMinNameLengthSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    #[test]
    fn should_report_a_function_name_that_is_too_short() {
        let findings = lint(super::provider(), "fun a() = 3");
        assert_eq!(messages(&findings), ["Function names should be at least 3 characters long."]);
    }

    #[test]
    fn should_report_a_function_name_that_is_too_short_base_on_config() {
        assert_eq!(lint_with(super::provider(), "minimumFunctionNameLength: 5", "fun four() = 3").len(), 1);
    }

    #[test]
    fn should_not_report_a_function_name_that_is_okay() {
        assert!(lint(super::provider(), "fun three() = 3").is_empty());
    }

    #[test]
    fn should_not_report_an_overridden_function_name_that_is_too_short() {
        let code = trim_indent(
            r#"
            class C : I {
                override fun tooShortButShouldNotBeReportedByDefault() {}
            }
            interface I { @Suppress("FunctionNameMinLength") fun tooShortButShouldNotBeReportedByDefault() }
            "#,
        );
        assert!(lint_with(super::provider(), "minimumFunctionNameLength: 50", &code).is_empty());
    }

    #[test]
    fn should_not_report_an_operator_function() {
        let code = trim_indent(
            r#"
            data class Point2D(var x: Int = 0, var y: Int = 0) {
                operator fun plus(another: Point2D): Point2D =
                    Point2D(x = x + another.x, y = y + another.y)
            }
            "#,
        );
        assert!(lint_with(super::provider(), "minimumFunctionNameLength: 5", &code).is_empty());
    }
}
