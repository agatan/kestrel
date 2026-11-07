//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/VariableMaxLength.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{kotlin_length, name_range};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DEFAULT_MAXIMUM_VARIABLE_NAME_LENGTH: i64 = 64;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "VariableMaxLength",
            rule_set: "naming",
            description: "Variable names should not be longer than the maximum set in detekt's configuration.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(VariableMaxLength {
                meta: meta.clone(),
                maximum_variable_name_length: config.int_or("maximumVariableNameLength", DEFAULT_MAXIMUM_VARIABLE_NAME_LENGTH),
            })
        },
    }
}

struct VariableMaxLength {
    meta: RuleMeta,
    maximum_variable_name_length: i64,
}

impl Rule for VariableMaxLength {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            if t.is_override(property) {
                continue;
            }
            let Some(name) = t.name(property) else { continue };
            if kotlin_length(name) as i64 > self.maximum_variable_name_length {
                let (start, end) = name_range(t, property);
                let message = format!("Variable names should be at most {} characters long.", self.maximum_variable_name_length);
                ctx.report_range(property, start, end, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/VariableMaxLengthSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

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
    fn should_not_report_a_variable_with_64_letters() {
        let code = "private val varThatIsExactly64LettersLongWhichYouMightNotWantToBelieveInLolz = 3";
        assert!(lint(super::provider(), code).is_empty());
    }

    #[test]
    fn should_not_report_an_overridden_variable_name_that_is_too_long() {
        let code = trim_indent(
            r#"
            class C : I {
                override val tooLongButShouldNotBeReported = "banana"
            }
            interface I : I2 {
                override val tooLongButShouldNotBeReported: String
            }
            interface I2 {
                @Suppress("VariableMaxLength") val tooLongButShouldNotBeReported: String
            }
            "#,
        );
        assert!(lint_with(super::provider(), "maximumVariableNameLength: 10", &code).is_empty());
    }

    #[test]
    fn should_report_a_variable_name_that_is_too_long() {
        let code = "private val thisVariableIsDefinitelyWayTooLongLongerThanEverythingAndShouldBeMuchShorter = 3";
        assert_eq!(messages(&lint(super::provider(), code)), ["Variable names should be at most 64 characters long."]);
    }
}
