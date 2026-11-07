//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ClassNamingRule.kt
//! and rules/internal/RegExIgnoringDiacriticsAndStrokesOnLetters.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper ClassName.kt (detekt contributors; Apache License 2.0).

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::*;
use regex::Regex;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ClassName",
            rule_set: RULE_SET,
            description:
                "Class or object name should start with an uppercase letter and use camel case.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ClassName { meta: meta.clone() }),
    }
}

/// `String.regExIgnoringDiacriticsAndStrokesOnLetters()` used with Kotlin `String.matches`
/// (whole-input match): `A-Z` -> `\p{Lu}`, `a-z` -> `\p{Ll}`, anchored at both ends.
///
/// Java's `\d` only matches ASCII digits whereas Rust's is Unicode aware, so patterns passed
/// here spell digits as `0-9` instead of `\d`.
pub(super) fn regex_ignoring_diacritics_and_strokes_on_letters(pattern: &str) -> Regex {
    let p = pattern.replace("A-Z", r"\p{Lu}").replace("a-z", r"\p{Ll}");
    Regex::new(&format!("^(?:{p})$")).expect("valid naming regex")
}

/// Debug names of `KtTokens.KEYWORDS` + `KtTokens.SOFT_KEYWORDS` without those containing an
/// uppercase character (`AS_SAFE`, `NOT_IN`, `NOT_IS`), as used by the naming rules.
pub(super) const KEYWORDS: &[&str] = &[
    // KtTokens.KEYWORDS
    "package",
    "as",
    "typealias",
    "class",
    "interface",
    "this",
    "super",
    "val",
    "var",
    "fun",
    "for",
    "null",
    "true",
    "false",
    "is",
    "in",
    "throw",
    "return",
    "break",
    "continue",
    "object",
    "if",
    "else",
    "while",
    "do",
    "try",
    "when",
    "typeof",
    // KtTokens.SOFT_KEYWORDS
    "file",
    "import",
    "where",
    "by",
    "get",
    "set",
    "abstract",
    "enum",
    "contract",
    "open",
    "inner",
    "override",
    "private",
    "public",
    "internal",
    "protected",
    "catch",
    "finally",
    "out",
    "final",
    "vararg",
    "reified",
    "dynamic",
    "companion",
    "constructor",
    "init",
    "sealed",
    "field",
    "property",
    "receiver",
    "param",
    "setparam",
    "delegate",
    "all",
    "lateinit",
    "data",
    "inline",
    "noinline",
    "tailrec",
    "external",
    "annotation",
    "crossinline",
    "const",
    "operator",
    "infix",
    "suspend",
    "expect",
    "actual",
    "value",
    "context",
    "error",
];

/// Kotlin `removeSurrounding("`")`.
pub(super) fn remove_surrounding_backticks(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('`') && s.ends_with('`') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// `isTokenKeywordBetweenBackticks()` on an IDENTIFIER's text.
pub(super) fn is_token_keyword_between_backticks(identifier_text: &str) -> bool {
    KEYWORDS.contains(&remove_surrounding_backticks(identifier_text))
}

static VALID_CLASS_NAME_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("[A-Z][A-Za-z0-9]*"));

struct ClassName {
    meta: RuleMeta,
}

impl Rule for ClassName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `allowBacktickedClassName` is set while visiting an import directive. Imports precede all
        // declarations in a valid file; in a file with misplaced imports (error recovery) only
        // declarations after the first JUnit Jupiter import would be allowed, which is mirrored
        // by comparing node ids (preorder positions).
        let junit_import = ctx.nodes(IMPORT_DIRECTIVE).iter().copied().find(|&imp| {
            tree.find_child(imp, DOT_QUALIFIED_EXPRESSION)
                .is_some_and(|dqe| tree.node_text(dqe).starts_with("org.junit.jupiter.api"))
        });
        // CLASS and OBJECT_DECLARATION in preorder (merged so findings keep visiting order).
        let mut decls: Vec<_> = ctx
            .nodes(CLASS)
            .iter()
            .chain(ctx.nodes(OBJECT_DECLARATION))
            .copied()
            .collect();
        decls.sort_unstable();
        for node in decls {
            let Some(identifier) = tree.find_child(node, IDENTIFIER) else {
                continue;
            };
            let text = tree.node_text(identifier);
            let allow_backticked_class_name = junit_import.is_some_and(|imp| imp < node);
            // `isTestClass()`: `BACK_TICKED_FUNCTION_NAME_REGEXP` = "`.*`" (no line terminators).
            let is_test_class = allow_backticked_class_name
                && text.len() >= 2
                && text.starts_with('`')
                && text.ends_with('`')
                && !text.contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']);
            if VALID_CLASS_NAME_REGEXP.is_match(text)
                || is_test_class
                || is_token_keyword_between_backticks(text)
            {
                continue;
            }
            emit(
                ctx,
                node,
                tree.start(identifier),
                "Class or object name should start with an uppercase letter and use camel case",
            );
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ClassNamingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use super::KEYWORDS;
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "ClassName";
    const MSG: &str =
        "Class or object name should start with an uppercase letter and use camel case";

    #[test]
    fn given_a_class_declaration_given_a_valid_class_name_then_do_not_emit() {
        lint(ID, "class Foo1").assert_no_violations();
    }

    #[test]
    fn given_a_class_declaration_given_an_invalid_class_name_then_do_emit() {
        lint(ID, "class foo").assert_violations(&[(1, 7, MSG)]);
        lint(ID, "class Foo_Bar").assert_violations(&[(1, 7, MSG)]);
    }

    #[test]
    fn given_a_class_with_name_between_backticks_given_a_file_that_does_not_import_a_class_from_t()
    {
        lint(ID, "class `foo`").assert_violations(&[(1, 7, MSG)]);
    }

    #[test]
    fn given_a_class_with_name_between_backticks_given_file_which_imports_a_class_from_the_junit() {
        let code = r#"import org.junit.jupiter.api.Nested
import org.junit.jupiter.api.Test

class FunTest {
    @Nested
    inner class `Some descriptive class name` {
        @Test
        fun `Some descriptive test name`() {}
    }
}"#;
        lint(ID, code).assert_no_violations();
    }

    #[test]
    fn given_a_class_declaration_given_class_with_a_disallowed_name_which_is_suppressed() {
        // ktlint's own suppression ids do not apply under the detekt wrapper.
        lint(
            ID,
            "@Suppress(\"ktlint:standard:class-naming\")\nclass Foo_Bar",
        )
        .assert_violations(&[(2, 7, MSG)]);
        lint(ID, "@Suppress(\"ClassName\")\nclass Foo_Bar").assert_no_violations();
    }

    #[test]
    fn given_an_object_declaration_given_a_valid_object_name_then_do_not_emit() {
        lint(ID, "object Foo").assert_no_violations();
    }

    #[test]
    fn given_an_object_declaration_given_an_invalid_object_name_then_do_emit() {
        lint(ID, "object foo").assert_violations(&[(1, 8, MSG)]);
        lint(ID, "object Foo_Bar").assert_violations(&[(1, 8, MSG)]);
    }

    #[test]
    fn given_an_object_declaration_given_object_with_a_disallowed_name_which_is_suppressed() {
        // ktlint's own suppression ids do not apply under the detekt wrapper.
        lint(
            ID,
            "@Suppress(\"ktlint:standard:class-naming\")\nobject Foo_Bar",
        )
        .assert_violations(&[(2, 8, MSG)]);
        lint(ID, "@Suppress(\"ClassName\")\nobject Foo_Bar").assert_no_violations();
    }

    #[test]
    fn issue_1757_given_a_class_name_containing_diacritics_is_allowed() {
        lint(ID, "class ŸèśThîsIsAllowed123").assert_no_violations();
    }

    #[test]
    fn issue_2352_given_a_keyword_then_allow_it_to_be_wrapped_between_backticks() {
        // `ktTokens()`: KEYWORDS + SOFT_KEYWORDS without AS_SAFE, NOT_IN, NOT_IS.
        for keyword in KEYWORDS {
            lint(ID, &format!("class `{keyword}`")).assert_no_violations();
        }
    }

    #[test]
    fn detekt_class_name_findings_cannot_be_corrected() {
        let t = lint(ID, "class foo");
        t.assert_formatted("class foo");
    }
}
