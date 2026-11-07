//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/PackageNameRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper PackageName.kt (detekt contributors; Apache License 2.0).

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::*;
use regex::Regex;

use super::class_name::regex_ignoring_diacritics_and_strokes_on_letters;
use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PackageName",
            rule_set: RULE_SET,
            description: "Checks package name is formatted correctly",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(PackageName { meta: meta.clone() }),
    }
}

/// `VALID_PACKAGE_NAME_REGEXP` (`\d` spelled `0-9`, see [`regex_ignoring_diacritics_and_strokes_on_letters`]).
static VALID_PACKAGE_NAME_REGEXP: LazyLock<Regex> = LazyLock::new(|| {
    regex_ignoring_diacritics_and_strokes_on_letters(r"[a-z_][a-zA-Z0-9_]*(\.[a-z_][a-zA-Z0-9_]*)*")
});

struct PackageName {
    meta: RuleMeta,
}

impl Rule for PackageName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(PACKAGE_DIRECTIVE) {
            // `firstChildNode?.nextCodeSibling20`
            let Some(expression) = tree
                .first_child(node)
                .and_then(|c| tree.next_code_sibling(c))
            else {
                continue;
            };
            if !matches!(
                tree.kind(expression),
                DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION
            ) {
                continue;
            }
            let text = tree.node_text(expression);
            if text.contains('_') {
                // The Kotlin inspections allow underscores as well, but ktlint has always forbidden them.
                emit(
                    ctx,
                    node,
                    tree.start(expression),
                    "Package name must not contain underscore",
                );
            } else if !VALID_PACKAGE_NAME_REGEXP.is_match(text) {
                emit(
                    ctx,
                    node,
                    tree.start(expression),
                    "Package name contains a disallowed character",
                );
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/PackageNameRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "PackageName";

    #[test]
    fn given_a_valid_single_level_package_name_then_do_not_emit() {
        lint(ID, "package foo").assert_no_violations();
    }

    #[test]
    fn given_a_valid_multi_level_package_name_then_do_not_emit() {
        lint(ID, "package foo.foo").assert_no_violations();
    }

    #[test]
    fn given_a_single_level_package_name_containing_an_underscore() {
        lint(ID, "package foo_bar").assert_violations(&[(
            1,
            9,
            "Package name must not contain underscore",
        )]);
    }

    #[test]
    fn given_a_multi_level_package_name_containing_an_underscore() {
        lint(ID, "package foo.foo_bar").assert_violations(&[(
            1,
            9,
            "Package name must not contain underscore",
        )]);
    }

    #[test]
    fn given_a_package_name_containing_a_forbidden_character_then_do_emit() {
        for name in ["Foo", "foo.Foo", "`foo bar`", "foo.`foo bar`"] {
            lint(ID, &format!("package {name}")).assert_violations(&[(
                1,
                9,
                "Package name contains a disallowed character",
            )]);
        }
    }

    #[test]
    fn given_class_with_a_disallowed_name_which_is_suppressed() {
        // ktlint's own suppression ids do not apply under the detekt wrapper.
        lint(
            ID,
            "@file:Suppress(\"ktlint:standard:package-name\")\npackage foo.foo_bar",
        )
        .assert_violations(&[(2, 9, "Package name must not contain underscore")]);
        lint(ID, "@file:Suppress(\"PackageName\")\npackage foo.foo_bar").assert_no_violations();
    }

    #[test]
    fn issue_1757_given_a_package_name_containing_diacritics_then_do_no_report_a_violation() {
        lint(ID, "package ÿèś.thîs.can.be.used").assert_no_violations();
    }

    // detekt RulesWhichCantBeCorrectedSpec
    #[test]
    fn detekt_package_name_findings_cannot_be_corrected() {
        let t = lint(ID, "package under_score");
        t.assert_violations(&[(1, 9, "Package name must not contain underscore")]);
        t.assert_formatted("package under_score");
    }
}
