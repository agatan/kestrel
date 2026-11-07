//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/FunctionNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util::is_containing_excluded_class_or_object;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionNaming",
            rule_set: "naming",
            description: "Function names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionNaming {
                function_pattern: regex(meta, config, "functionPattern", "[a-z][a-zA-Z0-9]*"),
                exclude_class_pattern: regex(meta, config, "excludeClassPattern", "$^"),
                meta: meta.clone(),
            })
        },
    }
}

struct FunctionNaming {
    meta: RuleMeta,
    function_pattern: JavaRegex,
    exclude_class_pattern: JavaRegex,
}

/// `(typeReference?.typeElement as? KtUserType)?.referencedName`.
fn return_type_name(t: &SyntaxTree, function: NodeId) -> Option<&str> {
    let type_element = t.type_element(t.type_reference(function)?)?;
    (t.kind(type_element) == USER_TYPE).then(|| t.user_type_referenced_name(type_element)).flatten()
}

impl Rule for FunctionNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            if t.is_override(function) {
                continue;
            }
            // `nameIdentifier.text`: backticks are kept (anonymous functions have none).
            let Some(ident) = t.name_identifier(function) else { continue };
            let function_name = t.node_text(ident);
            if !is_containing_excluded_class_or_object(t, function, &self.exclude_class_pattern)
                && !self.function_pattern.matches(function_name)
                && Some(function_name) != return_type_name(t, function)
            {
                let n = t.node(ident);
                let message = format!("Function names should match the pattern: {}", self.function_pattern.as_str());
                ctx.report_range(function, n.start, n.end, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/FunctionNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, trim_indent};

    #[test]
    fn allows_function_name_for_suppressing() {
        let code = trim_indent(
            r#"
            @Suppress("FunctionNaming")
            fun MY_FUN() {}
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn allows_anonymous_functions() {
        let code = trim_indent(
            r#"
            val f: (Int) -> Int = fun(i: Int): Int {
                return i + i
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn ignores_functions_in_classes_matching_exclude_class_pattern() {
        let code = trim_indent(
            r#"
            class WhateverTest {
                fun SHOULD_NOT_BE_FLAGGED() {}
            }
            "#,
        );
        assert!(lint_with(super::provider(), "excludeClassPattern: '.*Test$'", &code).is_empty());
    }

    #[test]
    fn flags_functions_inside_functions() {
        let code = trim_indent(
            r#"
            class C : I {
                override fun shouldNotBeFlagged() {
                    fun SHOULD_BE_FLAGGED() { }
                }
            }
            interface I { fun shouldNotBeFlagged() }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(starts(&findings), [(3, 13)]);
        assert_eq!(messages(&findings), ["Function names should match the pattern: [a-z][a-zA-Z0-9]*"]);
    }

    #[test]
    fn ignores_overridden_functions() {
        let code = trim_indent(
            r#"
            class C : I {
                override fun SHOULD_NOT_BE_FLAGGED() {}
            }
            interface I { @Suppress("FunctionNaming") fun SHOULD_NOT_BE_FLAGGED() }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_when_the_function_name_is_identical_to_the_type_of_the_result() {
        let code = trim_indent(
            r#"
            interface Foo
            private class FooImpl : Foo

            fun Foo(): Foo = FooImpl()
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_when_the_functions_name_equals_to_the_return_types_name_with_type_arguments() {
        let code = trim_indent(
            r#"
            interface Foo<T>
            fun <T> Foo(): Foo<T> = object : Foo<T> {}
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn flags_functions_with_bad_names_inside_overridden_functions_by_default() {
        let code = trim_indent(
            r#"
            class C : I {
                override fun SHOULD_BE_FLAGGED() {
                    fun SHOULD_BE_FLAGGED() {}
                }
            }
            interface I { @Suppress("FunctionNaming") fun SHOULD_BE_FLAGGED() }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), [(3, 13)]);
    }

    #[test]
    fn doesnt_allow_functions_with_backtick() {
        assert_eq!(starts(&lint(super::provider(), "fun `7his is a function name _`() = Unit")), [(1, 5)]);
    }

    #[test]
    fn should_use_custom_name_for_method() {
        let code = trim_indent(
            r#"
            class Foo {
                fun `name with back ticks`() {
                }
            }
            "#,
        );
        assert!(lint_with(super::provider(), "functionPattern: '^`.+`$'", &code).is_empty());
    }

    const EXCLUDE_CLASS_PATTERN_FUNCTION_REGEX_CODE: &str = r#"
        class Bar {
            fun MYFun() {}
        }

        object Foo {
            fun MYFun() {}
        }
    "#;

    #[test]
    fn should_exclude_classes_from_function_naming() {
        let code = trim_indent(EXCLUDE_CLASS_PATTERN_FUNCTION_REGEX_CODE);
        assert!(lint_with(super::provider(), "excludeClassPattern: 'Foo|Bar'", &code).is_empty());
    }

    #[test]
    fn should_report_a_function_name_that_begins_with_a_backtick_capitals_and_spaces() {
        assert_eq!(lint(super::provider(), "fun `Hi bye`() = 3").len(), 1);
    }

    #[test]
    #[should_panic(expected = "invalid configuration for naming>FunctionNaming>excludeClassPattern")]
    fn exclude_class_pattern_function_regex_code_cases_should_fail_with_invalid_regex_function_naming() {
        let code = trim_indent(EXCLUDE_CLASS_PATTERN_FUNCTION_REGEX_CODE);
        lint_with(super::provider(), "excludeClassPattern: '*Foo'", &code);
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
}
