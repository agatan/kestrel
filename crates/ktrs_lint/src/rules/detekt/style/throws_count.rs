//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ThrowsCount.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util_part1::{name_range, statements_skipping_guard_clauses, GuardKind};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThrowsCount",
            rule_set: "style",
            description: "Restrict the number of throw statements in methods.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ThrowsCount {
                meta: meta.clone(),
                max: config.int_or("max", 2),
                exclude_guard_clauses: config.bool_or("excludeGuardClauses", false),
            })
        },
    }
}

struct ThrowsCount {
    meta: RuleMeta,
    max: i64,
    exclude_guard_clauses: bool,
}

impl Rule for ThrowsCount {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            let statements = if self.exclude_guard_clauses {
                statements_skipping_guard_clauses(t, function, GuardKind::Throw)
            } else {
                t.body_block_expression(function).map(|b| t.block_statements(b)).unwrap_or_default()
            };
            // throws (statements included) whose closest enclosing function is `function`
            let count = statements
                .iter()
                .flat_map(|s| std::iter::once(*s).chain(t.descendants(*s)))
                .filter(|n| t.kind(*n) == THROW && t.ancestor_of_kind(*n, FUN) == Some(function))
                .count();
            if count as i64 > self.max {
                let name = t.name(function).unwrap_or("<no name provided>");
                let (start, end) = name_range(t, function);
                let message =
                    format!("Too many throw statements in the function {name}. The maximum number of allowed throw statements is {}.", self.max);
                ctx.report_range(function, start, end, message);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ThrowsCountSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, trim_indent};

    fn count(cfg: &str, code: &str) -> usize {
        lint_with(super::provider(), cfg, &trim_indent(code)).len()
    }

    #[test]
    fn a_function_with_an_empty_body_does_not_report_violation_by_default() {
        assert!(lint(super::provider(), "fun func() {}").is_empty());
    }

    #[test]
    fn a_function_without_a_body_does_not_report_violation_by_default() {
        assert!(lint(super::provider(), "fun func() = Unit").is_empty());
    }

    #[test]
    fn code_with_2_throw_expressions_does_not_report_violation() {
        let code = r#"
            import java.io.IOException

            fun f2(x: Int) {
                when (x) {
                    1 -> throw IOException()
                    2 -> throw IOException()
                }
            }
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn code_with_3_throw_expressions_reports_violation_by_default() {
        let code = trim_indent(
            r#"
            import java.io.IOException

            fun f1(x: Int) {
                when (x) {
                    1 -> throw IOException()
                    2 -> throw IOException()
                    3 -> throw IOException()
                }
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(
            messages(&findings),
            vec!["Too many throw statements in the function f1. The maximum number of allowed throw statements is 2."]
        );
    }

    #[test]
    fn code_with_an_override_function_with_3_throw_expressions_reports_violation_by_default() {
        let code = r#"
            import java.io.IOException

            override fun f3(x: Int) {
                when (x) {
                    1 -> throw IOException()
                    2 -> throw IOException()
                    3 -> throw IOException()
                }
            }
        "#;
        assert_eq!(count("", code), 1);
    }

    #[test]
    fn code_with_a_nested_function_with_3_throw_expressions_reports_violation_by_default() {
        let code = trim_indent(
            r#"
            import java.io.IOException

            fun foo(x: Int) {
                fun bar(x: Int) {
                    when (x) {
                        1 -> throw IOException()
                        2 -> throw IOException()
                        3 -> throw IOException()
                    }
                }
                return bar(x)
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), vec![(4, 9)]);
    }

    const MAX_3_CODE: &str = r#"
        import java.io.IOException

        fun f4(x: String?) {
            val denulled = x ?: throw IOException()
            val int = x?.toInt() ?: throw IOException()
            val double = x?.toDouble() ?: throw IOException()
        }
    "#;

    #[test]
    fn does_not_report_when_max_parameter_is_3() {
        assert_eq!(count("max: 3", MAX_3_CODE), 0);
    }

    #[test]
    fn reports_violation_when_max_parameter_is_2() {
        assert_eq!(count("max: 2", MAX_3_CODE), 1);
    }

    const ELVIS_GUARD: &str = r#"
        fun test(x: Int): Int {
            val y = x ?: throw Exception()
            when (x) {
                5 -> println("x=5")
                4 -> throw Exception()
            }
            throw Exception()
        }
    "#;

    #[test]
    fn elvis_guard_should_not_report_violation_with_exclude_guard_clauses_as_true() {
        assert_eq!(count("excludeGuardClauses: true", ELVIS_GUARD), 0);
    }

    #[test]
    fn elvis_guard_should_report_violation_with_exclude_guard_clauses_as_false() {
        assert_eq!(count("excludeGuardClauses: false", ELVIS_GUARD), 1);
    }

    const IF_GUARD: &str = r#"
        fun test(x: Int): Int {
            if(x == null) throw Exception()
            when (x) {
                5 -> println("x=5")
                4 -> throw Exception()
            }
            throw Exception()
        }
    "#;

    #[test]
    fn if_guard_should_not_report_violation_with_exclude_guard_clauses_as_true() {
        assert_eq!(count("excludeGuardClauses: true", IF_GUARD), 0);
    }

    #[test]
    fn if_guard_should_report_violation_with_exclude_guard_clauses_as_false() {
        assert_eq!(count("excludeGuardClauses: false", IF_GUARD), 1);
    }

    const INTERLEAVED: &str = r#"
        fun test(a: Int?, b: Int?): Int {
            val first = a.toString()
            if (a == null) throw IllegalArgumentException()
            val second = b.toString()
            if (b == null) throw IllegalArgumentException()
            throw IllegalStateException(first + second)
        }
    "#;

    #[test]
    fn should_not_count_guard_clauses_that_follow_local_variable_declarations() {
        assert_eq!(count("excludeGuardClauses: true", INTERLEAVED), 0);
    }

    #[test]
    fn should_count_the_throws_when_the_guard_clause_option_is_disabled() {
        assert_eq!(count("excludeGuardClauses: false", INTERLEAVED), 1);
    }

    #[test]
    fn should_report_violation_even_with_exclude_guard_clauses_as_true() {
        let code = r#"
            fun test(x: Int): Int {
                if (x < 4) {
                    println("x x is less than 4")
                    if (x < 2) {
                      println("x is also less than 2")
                      throw Exception()
                    }
                    throw Exception()
                }
                when (x) {
                    5 -> println("x=5")
                    4 -> throw Exception()
                }
                throw Exception()
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 1);
    }

    #[test]
    fn if_guard_not_first_should_report_the_violation_even_with_exclude_guard_clauses_as_true() {
        let code = r#"
            fun test(x: Int): Int {
                when (x) {
                    5 -> println("x=5")
                    4 -> throw Exception()
                }
                if (x < 4) throw Exception()
                throw Exception()
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 1);
    }

    #[test]
    fn elvis_guard_not_first_should_report_the_violation_even_with_exclude_guard_clauses_as_true() {
        let code = r#"
            fun test(x: Int): Int {
                when (x) {
                    5 -> println("x=5")
                    4 -> throw Exception()
                }
                val y = x ?: throw Exception()
                throw Exception()
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 1);
    }

    const MULTIPLE_GUARDS: &str = r#"
        fun multipleGuards(a: Int?, b: Any?, c: Int?) {
            if(a == null) throw Exception()
            val models = b as? Int ?: throw Exception()
            val position = c?.takeIf { it != -1 } ?: throw Exception()
            if(b !is String) {
                println("b is not a String")
                throw Exception()
            }

            throw Exception()
        }
    "#;

    #[test]
    fn multiple_guards_should_not_report_violation_with_exclude_guard_clauses_as_true() {
        assert_eq!(count("excludeGuardClauses: true", MULTIPLE_GUARDS), 0);
    }

    #[test]
    fn multiple_guards_should_report_violation_with_exclude_guard_clauses_as_false() {
        assert_eq!(count("excludeGuardClauses: false", MULTIPLE_GUARDS), 1);
    }
}
