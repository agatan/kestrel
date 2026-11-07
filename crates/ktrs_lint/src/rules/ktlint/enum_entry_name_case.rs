//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/EnumEntryNameCaseRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `enumEntryNameCasing` property from detekt-rules-ktlint-wrapper
//! EnumEntryNameCase.kt (detekt contributors; Apache License 2.0).

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::*;
use regex::Regex;

use super::class_name::{
    regex_ignoring_diacritics_and_strokes_on_letters, remove_surrounding_backticks,
};
use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EnumEntryNameCase",
            rule_set: RULE_SET,
            description: "Reports enum entries with names that don't meet standard conventions.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(EnumEntryNameCase {
                meta: meta.clone(),
                casing: EnumEntryNameCasing::parse(
                    &config.str_or("enumEntryNameCasing", "upper_or_camel_cases"),
                ),
            })
        },
    }
}

/// `EnumEntryNameCaseRule.EnumEntryNameCasing` (`ktlint_enum_entry_name_casing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnumEntryNameCasing {
    Upper,
    Camel,
    UpperOrCamel,
}

impl EnumEntryNameCasing {
    /// `LowerCasingPropertyType` + `SafeEnumValueParser`; an invalid value yields the property
    /// default `upper_or_camel_cases`.
    fn parse(s: &str) -> EnumEntryNameCasing {
        match s.to_ascii_lowercase().as_str() {
            "upper_cases" => EnumEntryNameCasing::Upper,
            "camel_cases" => EnumEntryNameCasing::Camel,
            _ => EnumEntryNameCasing::UpperOrCamel,
        }
    }

    fn regex(self) -> &'static Regex {
        // `\d` spelled `0-9`, see `regex_ignoring_diacritics_and_strokes_on_letters`.
        static UPPER: LazyLock<Regex> =
            LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("[A-Z][A-Z_0-9]*"));
        static CAMEL: LazyLock<Regex> = LazyLock::new(|| {
            regex_ignoring_diacritics_and_strokes_on_letters("[A-Z]([A-Za-z0-9]*)")
        });
        static UPPER_OR_CAMEL: LazyLock<Regex> = LazyLock::new(|| {
            regex_ignoring_diacritics_and_strokes_on_letters("[A-Z]([A-Za-z0-9]*|[A-Z_0-9]*)")
        });
        match self {
            EnumEntryNameCasing::Upper => &UPPER,
            EnumEntryNameCasing::Camel => &CAMEL,
            EnumEntryNameCasing::UpperOrCamel => &UPPER_OR_CAMEL,
        }
    }

    fn violation(self) -> &'static str {
        match self {
            EnumEntryNameCasing::Upper => "Enum entry name should be uppercase underscore-separated names like \"ENUM_ENTRY\"",
            EnumEntryNameCasing::Camel => "Enum entry name should be upper camel-case like \"EnumEntry\"",
            EnumEntryNameCasing::UpperOrCamel => {
                "Enum entry name should be uppercase underscore-separated names like \"ENUM_ENTRY\" or upper camel-case like \"EnumEntry\""
            }
        }
    }
}

struct EnumEntryNameCase {
    meta: RuleMeta,
    casing: EnumEntryNameCasing,
}

impl Rule for EnumEntryNameCase {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let regex = self.casing.regex();
        for &node in ctx.nodes(ENUM_ENTRY) {
            let Some(name_node) = tree.find_child(node, IDENTIFIER) else {
                continue;
            };
            // `KtPsiUtil.unquoteIdentifier`
            let name = remove_surrounding_backticks(tree.node_text(name_node));
            if !regex.is_match(name) {
                emit(ctx, node, tree.start(node), self.casing.violation());
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/EnumEntryNameCaseRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "EnumEntryNameCase";
    const UPPER_OR_CAMEL: &str =
        "Enum entry name should be uppercase underscore-separated names like \"ENUM_ENTRY\" or upper camel-case like \"EnumEntry\"";

    #[test]
    fn given_enum_values_in_upper_underscores_notation_are_allowed() {
        let code = r#"enum class SomeEnum {
    FOO,
    FOO_BAR,
    FOO__BAR,
    FOO_BAR_
}"#;
        lint(ID, code).assert_no_violations();
    }

    #[test]
    fn given_enum_values_in_upper_underscores_notation_and_starting_with_underscore_is_not_allowe()
    {
        let code = r#"enum class SomeEnum {
    _FOO
}"#;
        lint(ID, code).assert_violations(&[(2, 5, UPPER_OR_CAMEL)]);
    }

    #[test]
    fn given_enum_values_in_upper_camelcase_notation_are_allowed() {
        let code = r#"enum class SomeEnum {
    FooBar
}"#;
        lint(ID, code).assert_no_violations();
    }

    #[test]
    fn given_enum_values_in_invalid_formats_should_trigger_lint_errors() {
        let code = r#"enum class FirstEnum {
    foo,
    bAr,
    Foo_Bar,
}"#;
        lint(ID, code).assert_violations(&[
            (2, 5, UPPER_OR_CAMEL),
            (3, 5, UPPER_OR_CAMEL),
            (4, 5, UPPER_OR_CAMEL),
        ]);
    }

    #[test]
    fn issue_1530_given_enum_values_containing_diacritics_are_allowed() {
        let code = r#"enum class SomeEnum {
    ŸÈŚ_THÎS_IS_ALLOWED_123,
    ŸèśThîsIsAllowed123,
}"#;
        lint(ID, code).assert_no_violations();
    }

    const ISSUE_2835_CODE: &str = r#"enum class SomeEnum {
    UPPER_CASE,
    CamelCase,
}"#;

    #[test]
    fn issue_2835_given_that_ktlint_enum_entry_name_casing_is_not_set_then_allow_both() {
        lint(ID, ISSUE_2835_CODE).assert_no_violations();
    }

    #[test]
    fn issue_2835_given_that_ktlint_enum_entry_name_casing_is_upper_or_camel_cases_then_allow_both()
    {
        lint(ID, ISSUE_2835_CODE)
            .prop("enumEntryNameCasing", "upper_or_camel_cases")
            .assert_no_violations();
    }

    #[test]
    fn issue_2835_given_that_ktlint_enum_entry_name_casing_is_upper_cases_then_allow_only_upper_cases(
    ) {
        lint(ID, ISSUE_2835_CODE)
            .prop("enumEntryNameCasing", "upper_cases")
            .assert_violations(&[(3, 5, "Enum entry name should be uppercase underscore-separated names like \"ENUM_ENTRY\"")]);
    }

    #[test]
    fn issue_2835_given_that_ktlint_enum_entry_name_casing_is_camel_cases_then_allow_only_camel_cases(
    ) {
        lint(ID, ISSUE_2835_CODE)
            .prop("enumEntryNameCasing", "camel_cases")
            .assert_violations(&[(
                2,
                5,
                "Enum entry name should be upper camel-case like \"EnumEntry\"",
            )]);
    }

    // detekt RulesWhichCantBeCorrectedSpec
    #[test]
    fn detekt_enum_entry_name_case_cannot_be_corrected() {
        let t = lint(ID, "enum class Enum { violation_triggering_name }");
        t.assert_violations(&[(1, 19, UPPER_OR_CAMEL)]);
        t.assert_formatted("enum class Enum { violation_triggering_name }");
    }
}
