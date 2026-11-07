//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/CyclomaticComplexMethod.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

// detekt's rule declares its own (sorted) copy of the same set.
use super::metrics::cyclomatic_complexity::{calculate, CyclomaticConfig, DEFAULT_NESTING_FUNCTIONS};
use super::{name_as_safe_name, outermost_functions, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CyclomaticComplexMethod",
            rule_set: "complexity",
            description: "Prefer splitting up complex methods into smaller, easier to test methods.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(CyclomaticComplexMethod {
                meta: meta.clone(),
                allowed_complexity: config.int_or("allowedComplexity", 14),
                ignore_single_when_expression: config.bool_or("ignoreSingleWhenExpression", false),
                metric: CyclomaticConfig {
                    ignore_simple_when_entries: config.bool_or("ignoreSimpleWhenEntries", false),
                    ignore_nesting_functions: config.bool_or("ignoreNestingFunctions", false),
                    ignore_local_functions: config.bool_or("ignoreLocalFunctions", false),
                    nesting_functions: config.str_list_or("nestingFunctions", DEFAULT_NESTING_FUNCTIONS),
                },
            })
        },
    }
}

struct CyclomaticComplexMethod {
    meta: RuleMeta,
    allowed_complexity: i64,
    ignore_single_when_expression: bool,
    metric: CyclomaticConfig,
}

/// `hasSingleWhenExpression(function.bodyExpression)`.
fn has_single_when_expression(t: &SyntaxTree, body: Option<NodeId>) -> bool {
    let Some(body) = body else { return false };
    match t.kind(body) {
        BLOCK => {
            let statements = t.block_statements(body);
            let [statement] = statements[..] else {
                return false;
            };
            t.kind(statement) == WHEN
                || (t.kind(statement) == RETURN && t.returned_expression(statement).is_some_and(|r| t.kind(r) == WHEN))
        }
        // `fun test() = when { ... }`
        WHEN => true,
        _ => false,
    }
}

impl Rule for CyclomaticComplexMethod {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for f in outermost_functions(ctx) {
            if self.ignore_single_when_expression && has_single_when_expression(t, t.body_expression(f)) {
                continue;
            }
            let complexity = calculate(t, f, &self.metric);
            if complexity as i64 > self.allowed_complexity {
                let msg = format!(
                    "The function {} appears to be too complex based on Cyclomatic Complexity (complexity: {complexity}). The maximum allowed complexity for methods is set to '{}'",
                    name_as_safe_name(ctx, f),
                    self.allowed_complexity
                );
                report_at_name(ctx, f, msg);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/CyclomaticComplexMethodSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, trim_indent};

    const DEFAULT: &str = "allowedComplexity: 1";

    fn count(config: &str, code: &str) -> usize {
        lint_with(super::provider(), config, &trim_indent(code)).len()
    }

    #[test]
    fn counts_different_loops() {
        let code = r#"
            fun test() {
                for (i in 1..10) {}
                while (true) {}
                do {} while(true)
                (1..10).forEach {}
            }
        "#;
        assert_eq!(count(DEFAULT, code), 1);
    }

    #[test]
    fn counts_catch_blocks() {
        let code = r#"
            fun test() {
                try {} catch(e: IllegalArgumentException) {} catch(e: Exception) {} finally {}
            }
        "#;
        assert_eq!(count(DEFAULT, code), 1);
    }

    #[test]
    fn counts_nested_conditional_statements() {
        let code = r#"
            fun test() {
                try {
                    while (true) {
                        if (true) {
                            when ("string") {
                                "" -> println()
                                else -> println()
                            }
                        }
                    }
                } finally {
                    // only catches count
                }
            }
        "#;
        assert_eq!(count(DEFAULT, code), 1);
    }

    const NESTING_CODE: &str = r#"
        fun test() {
            for (i in 1..10) {}
            (1..10).forEach {}
        }
    "#;

    fn assert_expected_complexity_value(config: &str, expected_value: u32) {
        let findings = lint_with(super::provider(), config, &trim_indent(NESTING_CODE));
        assert_eq!(starts(&findings), vec![(1, 5)]);
        let expected = format!(
            "The function test appears to be too complex based on Cyclomatic Complexity (complexity: {expected_value}). The maximum allowed complexity for methods is set to '1'"
        );
        assert_eq!(messages(&findings), vec![expected.as_str()]);
    }

    #[test]
    fn nesting_functions_counts_three_with_nesting_function_for_each() {
        assert_expected_complexity_value("allowedComplexity: 1\nignoreNestingFunctions: false", 3);
    }

    #[test]
    fn nesting_functions_can_ignore_nesting_functions_like_for_each() {
        assert_expected_complexity_value("allowedComplexity: 1\nignoreNestingFunctions: true", 2);
    }

    #[test]
    fn nesting_functions_skips_all_if_if_the_nested_functions_is_empty() {
        assert_expected_complexity_value("allowedComplexity: 1\nnestingFunctions: []", 2);
    }

    #[test]
    fn nesting_functions_skips_for_each_as_it_is_not_specified() {
        assert_expected_complexity_value("allowedComplexity: 1\nnestingFunctions: ['let', 'apply', 'also']", 2);
    }

    const SEVERAL_COMPLEX_METHODS: &str = r#"
        // reports 1 - only if ignoreSingleWhenExpression = false
        fun complexMethodWithSingleWhen1(i: Int) =
            when (i) {
                1 -> print("one")
                2 -> print("two")
                3 -> print("three")
                else -> print(i)
            }

        // reports 1 - only if ignoreSingleWhenExpression = false
        fun complexMethodWithSingleWhen2(i: Int) {
            when (i) {
                1 -> print("one")
                2 -> print("two")
                3 -> print("three")
                else -> print(i)
            }
        }

        // reports 1 - only if ignoreSingleWhenExpression = false
        fun complexMethodWithSingleWhen3(i: Int): String {
            return when (i) {
                1 -> "one"
                2 -> "two"
                3 -> "three"
                else -> ""
            }
        }

        // reports 1 - only if ignoreSingleWhenExpression = false
        fun complexMethodWithSingleWhen4(i: Int) = when (i) {
            1 -> "one"
            2 -> "two"
            3 -> "three"
            else -> ""
        }

        // reports 1
        fun complexMethodWith2Statements(i: Int) {
            when (i) {
                1 -> print("one")
                2 -> print("two")
                3 -> print("three")
                else -> print(i)
            }
            if (i == 1) {
            }
        }
    "#;

    #[test]
    fn does_not_report_complex_methods_with_a_single_when_expression() {
        let findings =
            lint_with(super::provider(), "allowedComplexity: 4\nignoreSingleWhenExpression: true", &trim_indent(SEVERAL_COMPLEX_METHODS));
        assert_eq!(starts(&findings), vec![(39, 5)]);
    }

    #[test]
    fn reports_all_complex_methods() {
        let findings = lint_with(super::provider(), "allowedComplexity: 4", &trim_indent(SEVERAL_COMPLEX_METHODS));
        assert_eq!(starts(&findings), vec![(2, 5), (11, 5), (21, 5), (31, 5), (39, 5)]);
    }

    #[test]
    fn does_not_report_function_that_has_exactly_the_allowed_complexity() {
        let code = r#"
            fun complexMethodWith2Statements(i: Int) {
                when (i) {
                    1 -> print("one")
                    2 -> print("two")
                    3 -> print("three")
                    else -> print(i)
                }
                if (i == 1) {
                }
            }
        "#;
        assert_eq!(count("allowedComplexity: 6", code), 0);
    }

    #[test]
    fn does_not_trip_for_a_reasonable_amount_of_simple_when_entries_when_ignore_simple_when_entries_is_true() {
        let code = r#"
            fun f() {
                val map = HashMap<Any, String>()
                for ((key, value) in map) {
                    when (key) {
                        is Int -> print("int")
                        is String -> print("String")
                        is Float -> print("Float")
                        is Double -> print("Double")
                        is Byte -> print("Byte")
                        is Short -> print("Short")
                        is Long -> print("Long")
                        is Boolean -> print("Boolean")
                        else -> throw IllegalArgumentException("Unexpected type value")
                    }
                }
            }
        "#;
        assert_eq!(count("ignoreSimpleWhenEntries: true", code), 0);
    }

    #[test]
    fn should_not_count_these_overridden_functions_to_base_functions_complexity() {
        let code = r#"
            fun f(): List<Any> {
                return object : List<Any> {
                    override val size: Int get() = TODO("not implemented")

                    override fun contains(element: Any): Boolean {
                        TODO("not implemented")
                    }

                    override fun containsAll(elements: Collection<Any>): Boolean {
                        TODO("not implemented")
                    }

                    override fun get(index: Int): Any {
                        TODO("not implemented")
                    }

                    override fun indexOf(element: Any): Int {
                        TODO("not implemented")
                    }

                    override fun isEmpty(): Boolean {
                        TODO("not implemented")
                    }

                    override fun iterator(): Iterator<Any> {
                        TODO("not implemented")
                    }

                    override fun lastIndexOf(element: Any): Int {
                        TODO("not implemented")
                    }

                    override fun listIterator(): ListIterator<Any> {
                        TODO("not implemented")
                    }

                    override fun listIterator(index: Int): ListIterator<Any> {
                        TODO("not implemented")
                    }

                    override fun subList(fromIndex: Int, toIndex: Int): List<Any> {
                        TODO("not implemented")
                    }
                }
            }
        "#;
        assert!(lint(super::provider(), &trim_indent(code)).is_empty());
    }
}
