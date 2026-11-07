//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/VariableMinLength.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{kotlin_length, name_range};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DEFAULT_MINIMUM_VARIABLE_NAME_LENGTH: i64 = 1;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "VariableMinLength",
            rule_set: "naming",
            description: "Variable names should not be shorter than the minimum set in detekt's configuration.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(VariableMinLength {
                meta: meta.clone(),
                minimum_variable_name_length: config.int_or("minimumVariableNameLength", DEFAULT_MINIMUM_VARIABLE_NAME_LENGTH),
            })
        },
    }
}

struct VariableMinLength {
    meta: RuleMeta,
    minimum_variable_name_length: i64,
}

impl Rule for VariableMinLength {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            // `isSingleUnderscore()`: `nameIdentifier.text == "_"` (a backticked `_` is checked).
            if t.is_override(property) || t.name_text(property) == Some("_") {
                continue;
            }
            let Some(name) = t.name(property) else { continue };
            if (kotlin_length(name) as i64) < self.minimum_variable_name_length {
                let (start, end) = name_range(t, property);
                let message = format!("Variable names should be at least {} characters long.", self.minimum_variable_name_length);
                ctx.report_range(property, start, end, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/VariableMinLengthSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    const MIN_2: &str = "minimumVariableNameLength: 2";

    #[test]
    fn custom_minimum_length_reports_a_very_short_variable_name() {
        let findings = lint_with(super::provider(), MIN_2, "private val a = 3");
        assert_eq!(messages(&findings), ["Variable names should be at least 2 characters long."]);
    }

    #[test]
    fn custom_minimum_length_does_not_report_a_variable_with_only_a_single_underscore() {
        let code = trim_indent(
            r#"
            class C {
                val prop: (Int) -> Unit = { _ -> Unit }
            }
            "#,
        );
        assert!(lint_with(super::provider(), MIN_2, &code).is_empty());
    }

    #[test]
    fn custom_minimum_length_does_not_report_a_local_property_named_with_a_single_underscore() {
        let code = trim_indent(
            r#"
            fun foo() {
                val _ = 1
            }
            "#,
        );
        assert!(lint_with(super::provider(), MIN_2, &code).is_empty());
    }

    #[test]
    fn custom_minimum_length_does_report_a_backtick_escaped_underscore_local_property() {
        let code = trim_indent(
            r#"
            fun foo() {
                val `_` = 1
            }
            "#,
        );
        assert_eq!(lint_with(super::provider(), MIN_2, &code).len(), 1);
    }

    #[test]
    fn should_not_report_a_variable_name_that_is_okay() {
        assert!(lint(super::provider(), "private val thisOneIsCool = 3").is_empty());
    }

    #[test]
    fn should_not_report_a_variable_with_single_letter_name() {
        assert!(lint(super::provider(), "private val a = 3").is_empty());
    }

    #[test]
    fn should_not_report_underscore_variable_names() {
        let code = trim_indent(
            r#"
            fun getResult(): Pair<String, String> = TODO()
            fun function() {
                val (_, status) = getResult()
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_report_an_overridden_variable_name_that_is_too_short() {
        let code = trim_indent(
            r#"
            class C : I {
                override val shortButOk = "banana"
            }
            interface I : I2 {
                override val shortButOk: String
            }
            interface I2 {
                @Suppress("VariableMinLength") val shortButOk: String
            }
            "#,
        );
        assert!(lint_with(super::provider(), "minimumVariableNameLength: 15", &code).is_empty());
    }
}
