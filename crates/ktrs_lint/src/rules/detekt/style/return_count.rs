//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ReturnCount.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part1::{name_range, path_glob_regexes, statements_skipping_guard_clauses, GuardKind};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ReturnCount",
            rule_set: "style",
            description: "Restrict the number of return statements in methods.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ReturnCount {
                meta: meta.clone(),
                max: config.int_or("max", 2),
                excluded_functions: path_glob_regexes(meta, config, "excludedFunctions", &["equals"]),
                exclude_labeled: config.bool_or("excludeLabeled", false),
                exclude_return_from_lambda: config.bool_or("excludeReturnFromLambda", true),
                exclude_guard_clauses: config.bool_or("excludeGuardClauses", false),
            })
        },
    }
}

struct ReturnCount {
    meta: RuleMeta,
    max: i64,
    excluded_functions: Vec<JavaRegex>,
    exclude_labeled: bool,
    exclude_return_from_lambda: bool,
    exclude_guard_clauses: bool,
}

impl Rule for ReturnCount {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            let name = t.name(function);
            if name.is_some_and(|n| self.excluded_functions.iter().any(|r| r.matches(n))) {
                continue;
            }
            let count = self.count_return_statements(t, function);
            if count as i64 > self.max {
                let (start, end) = name_range(t, function);
                let message = format!(
                    "Function {} has {count} return statements which exceeds the limit of {}.",
                    name.unwrap_or("null"),
                    self.max
                );
                ctx.report_range(function, start, end, message);
            }
        }
    }
}

impl ReturnCount {
    fn count_return_statements(&self, t: &SyntaxTree, function: NodeId) -> usize {
        let statements = if self.exclude_guard_clauses {
            statements_skipping_guard_clauses(t, function, GuardKind::Return)
        } else {
            t.body_block_expression(function).map(|b| t.block_statements(b)).unwrap_or_default()
        };
        statements
            .iter()
            .flat_map(|s| std::iter::once(*s).chain(t.descendants(*s)))
            .filter(|r| t.kind(*r) == RETURN && !self.is_excluded(t, *r) && t.ancestor_of_kind(*r, FUN) == Some(function))
            .count()
    }

    fn is_excluded(&self, t: &SyntaxTree, ret: NodeId) -> bool {
        let labeled = t.target_label(ret).is_some();
        (self.exclude_return_from_lambda && labeled && is_in_lambda_before_function(t, ret)) || (self.exclude_labeled && labeled)
    }
}

/// `getParentOfType<KtLambdaExpression>(strict = true, KtNamedFunction::class.java) != null`.
fn is_in_lambda_before_function(t: &SyntaxTree, id: NodeId) -> bool {
    t.ancestors(id).take_while(|a| t.kind(*a) != FUN).any(|a| t.kind(a) == LAMBDA_EXPRESSION)
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ReturnCountSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    fn count(cfg: &str, code: &str) -> usize {
        lint_with(super::provider(), cfg, &trim_indent(code)).len()
    }

    #[test]
    fn a_function_without_a_body_does_not_report_violation_by_default() {
        assert_eq!(count("", "fun func() = Unit"), 0);
    }

    #[test]
    fn a_function_with_an_empty_body_does_not_report_violation_by_default() {
        assert_eq!(count("", "fun func() {}"), 0);
    }

    #[test]
    fn if_guard_and_2_returns_should_not_get_flagged_for_if_condition_guard_clauses() {
        let code = r#"
            fun test(x: Int): Int {
                if (x < 4) return 0
                when (x) {
                    5 -> println("x=5")
                    4 -> return 4
                }
                return 6
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 0);
    }

    const IF_GUARD_WITH_BODY: &str = r#"
        fun test(x: Int): Int {
            if (x < 4) {
                println("x x is less than 4")
                return 0
            }
            when (x) {
                5 -> println("x=5")
                4 -> return 4
            }
            return 6
        }
    "#;

    #[test]
    fn if_guard_with_body_should_not_get_flagged_for_if_condition_guard_clauses() {
        assert_eq!(count("excludeGuardClauses: true", IF_GUARD_WITH_BODY), 0);
    }

    #[test]
    fn if_guard_with_body_should_get_flagged_without_guard_clauses() {
        assert_eq!(count("excludeGuardClauses: false", IF_GUARD_WITH_BODY), 1);
    }

    #[test]
    fn should_report_a_too_complicated_if_statement_for_being_a_guard_clause_with_exclude_guard_clauses_on() {
        let code = r#"
            fun test(x: Int): Int {
                if (x < 4) {
                    println("x x is less than 4")
                    if (x < 2) {
                      println("x is also less than 2")
                      return 1
                    }
                    return 0
                }
                when (x) {
                    5 -> println("x=5")
                    4 -> return 4
                }
                return 6
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 1);
    }

    #[test]
    fn should_not_get_flagged_for_elvis_operator_guard_clauses() {
        let code = r#"
            fun test(x: Int): Int {
                val y = x ?: return 0
                when (x) {
                    5 -> println("x=5")
                    4 -> return 4
                }
                return 6
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 0);
    }

    #[test]
    fn should_get_flagged_for_an_if_condition_guard_clause_which_is_not_the_first_statement() {
        let code = r#"
            fun test(x: Int): Int {
                when (x) {
                    5 -> println("x=5")
                    4 -> return 4
                }
                if (x < 4) return 0
                return 6
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 1);
    }

    #[test]
    fn should_get_flagged_for_an_elvis_guard_clause_which_is_not_the_first_statement() {
        let code = r#"
            fun test(x: Int): Int {
                when (x) {
                    5 -> println("x=5")
                    4 -> return 4
                }
                val y = x ?: return 0
                return 6
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true", code), 1);
    }

    const INTERLEAVED: &str = r#"
        fun test(a: Int?, b: Int?): Int {
            val first = a.toString()
            if (a == null) return 0
            val second = b.toString()
            if (b == null) return 1
            return first.length + second.length
        }
    "#;

    #[test]
    fn should_not_count_guard_clauses_that_follow_local_variable_declarations() {
        assert_eq!(count("excludeGuardClauses: true", INTERLEAVED), 0);
    }

    #[test]
    fn should_count_the_returns_when_the_guard_clause_option_is_disabled() {
        assert_eq!(count("excludeGuardClauses: false", INTERLEAVED), 1);
    }

    const MULTIPLE_GUARDS: &str = r#"
        var x = 1
        fun multipleGuards(a: Int?, b: Any?, c: Int?, d: Int?) {
            if(a == null) return
            val models = b as? Int ?: return
            val position = c?.takeIf { it != -1 } ?: return
            x = d ?: return
            if(b !is String) {
                println("b is not a String")
                return
            }

            return
        }
    "#;

    #[test]
    fn should_not_count_all_four_guard_clauses() {
        assert_eq!(count("excludeGuardClauses: true", MULTIPLE_GUARDS), 0);
    }

    #[test]
    fn should_count_all_four_guard_clauses() {
        assert_eq!(count("excludeGuardClauses: false", MULTIPLE_GUARDS), 1);
    }

    #[test]
    fn should_ignore_first_super_call() {
        let code = r#"
            open class A {
                open fun a(list: List<Int>) {

                }
            }

            class B: A() {
                override fun a(list: List<Int>) {
                    super.a(list)

                    if (list.isEmpty()) return
                    if (list.contains(-1)) return
                    if (list.contains(-2)) return
                    if (list.contains(-3)) return
                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true\nmax: 0", code), 0);
    }

    #[test]
    fn should_ignore_in_between_guard_clauses() {
        let code = r#"
            open class A {
                open fun a(list: List<Int>) {

                }
            }

            class B: A() {
                override fun a(list: List<Int>) {
                    if (list.isEmpty()) return
                    if (list.contains(-1)) return
                    super.a(list)
                    if (list.contains(-2)) return
                    if (list.contains(-3)) return
                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true\nmax: 0", code), 0);
    }

    #[test]
    fn should_ignore_last_super_call() {
        let code = r#"
            open class A {
                open fun a(list: List<Int>) {

                }
            }

            class B: A() {
                override fun a(list: List<Int>) {
                    if (list.isEmpty()) return
                    if (list.contains(-1)) return
                    if (list.contains(-2)) return
                    if (list.contains(-3)) return

                    super.a(list)
                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true\nmax: 0", code), 0);
    }

    #[test]
    fn should_work_normally_with_super_call_in_between_and_with_exclude_guard_clauses_false() {
        let code = r#"
            open class A {
                open fun a(list: List<Int>) {

                }
            }

            class B: A() {
                override fun a(list: List<Int>) {
                    if (list.isEmpty()) return
                    if (list.contains(-1)) return
                    super.a(list)
                    if (list.contains(-2)) return
                    if (list.contains(-3)) return

                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: false\nmax: 3", code), 1);
    }

    const THREE_RETURNS: &str = r#"
        fun test(x: Int): Int {
            when (x) {
                5 -> println("x=5")
                4 -> return 4
                3 -> return 3
            }
            return 6
        }
    "#;

    #[test]
    fn three_returns_should_get_flagged_by_default() {
        let findings = lint_with(super::provider(), "", &trim_indent(THREE_RETURNS));
        assert_eq!(messages(&findings), vec!["Function test has 3 return statements which exceeds the limit of 2."]);
    }

    #[test]
    fn three_returns_should_not_get_flagged_when_max_value_is_3() {
        assert_eq!(count("max: 3", THREE_RETURNS), 0);
    }

    #[test]
    fn three_returns_should_get_flagged_when_max_value_is_1() {
        assert_eq!(count("max: 1", THREE_RETURNS), 1);
    }

    const TWO_RETURNS: &str = r#"
        fun test(x: Int): Int {
            when (x) {
                5 -> println("x=5")
                4 -> return 4
            }
            return 6
        }
    "#;

    #[test]
    fn two_returns_should_not_get_flagged_by_default() {
        assert_eq!(count("", TWO_RETURNS), 0);
    }

    #[test]
    fn two_returns_should_not_get_flagged_when_max_value_is_2() {
        assert_eq!(count("max: 2", TWO_RETURNS), 0);
    }

    #[test]
    fn two_returns_should_get_flagged_when_max_value_is_1() {
        assert_eq!(count("max: 1", TWO_RETURNS), 1);
    }

    #[test]
    fn a_function_is_ignored_should_not_get_flagged() {
        assert_eq!(count("max: 2\nexcludedFunctions: ['test']", THREE_RETURNS), 0);
    }

    const SUBSET: &str = r#"
        fun factorial(x: Int): Int {
            when (x) {
                5 -> println("x=5")
                4 -> return 4
                3 -> return 3
            }
            return 6
        }

        fun fac(x: Int): Int {
            when (x) {
                5 -> println("x=5")
                4 -> return 4
                3 -> return 3
            }
            return 6
        }

        fun fansOfFactorial(x: Int): Int {
            when (x) {
                5 -> println("x=5")
                4 -> return 4
                3 -> return 3
            }
            return 6
        }
    "#;

    #[test]
    fn should_flag_none_of_the_ignored_functions() {
        assert_eq!(count("max: 2\nexcludedFunctions: ['factorial', 'fac']", SUBSET), 1);
    }

    #[test]
    fn should_flag_none_of_the_ignored_functions_using_globbing() {
        assert_eq!(count("max: 2\nexcludedFunctions: ['fa*ctorial']", SUBSET), 1);
    }

    #[test]
    fn should_not_get_flag_when_returns_is_in_inner_object() {
        let code = r#"
            fun test(x: Int): Int {
                val a = object {
                    fun test2(x: Int): Int {
                        when (x) {
                            5 -> println("x=5")
                            else -> return 0
                        }
                        return 6
                    }
                }
                when (x) {
                    5 -> println("x=5")
                    else -> return 0
                }
                return 6
            }
        "#;
        assert_eq!(count("max: 2", code), 0);
    }

    #[test]
    fn should_not_get_flag_when_returns_is_in_2_inner_objects() {
        let code = r#"
            fun test(x: Int): Int {
                val a = object {
                    fun test2(x: Int): Int {
                        val b = object {
                            fun test3(x: Int): Int {
                                when (x) {
                                    5 -> println("x=5")
                                    else -> return 0
                                }
                                return 6
                            }
                        }
                        when (x) {
                            5 -> println("x=5")
                            else -> return 0
                        }
                        return 6
                    }
                }
                when (x) {
                    5 -> println("x=5")
                    else -> return 0
                }
                return 6
            }
        "#;
        assert_eq!(count("max: 2", code), 0);
    }

    #[test]
    fn should_get_flagged_when_returns_is_in_inner_object() {
        let code = r#"
            fun test(x: Int): Int {
                val a = object {
                    fun test2(x: Int): Int {
                        val b = object {
                            fun test3(x: Int): Int {
                                when (x) {
                                    5 -> println("x=5")
                                    else -> return 0
                                }
                                return 6
                            }
                        }
                        when (x) {
                            5 -> println("x=5")
                            else -> return 0
                        }
                        return 6
                    }
                }
                when (x) {
                    5 -> println("x=5")
                    4 -> return 4
                    3 -> return 3
                    else -> return 0
                }
                return 6
            }
        "#;
        assert_eq!(count("max: 2", code), 1);
    }

    const LABELED: &str = r#"
        fun readUsers(name: String): Flowable<User> {
        return userDao.read(name)
            .flatMap {
                if (it.isEmpty()) return@flatMap Flowable.empty<User>()
                return@flatMap Flowable.just(it[0])
            }
        }
    "#;

    #[test]
    fn should_not_count_labeled_returns_from_lambda_by_default() {
        assert_eq!(count("", LABELED), 0);
    }

    #[test]
    fn should_count_labeled_returns_from_lambda_when_activated() {
        assert_eq!(count("excludeReturnFromLambda: false", LABELED), 1);
    }

    #[test]
    fn should_be_empty_when_labeled_returns_are_de_activated() {
        assert_eq!(count("excludeLabeled: true\nexcludeReturnFromLambda: false", LABELED), 0);
    }

    const EXPLICIT_LABEL: &str = r#"
        fun test() {
            listOf(1, 2, 3, 4, 5).forEach lit@{
                if (it == 3) return@lit
                if (it == 4) return@lit
            }
            return
        }
    "#;

    #[test]
    fn should_count_labeled_return_of_lambda_with_explicit_label() {
        assert_eq!(count("excludeReturnFromLambda: false", EXPLICIT_LABEL), 1);
    }

    #[test]
    fn should_not_count_labeled_return_of_lambda_with_explicit_label_when_deactivated_by_default() {
        assert_eq!(count("", EXPLICIT_LABEL), 0);
    }

    #[test]
    fn exclude_return_from_lambda_should_take_precedence_over_exclude_labeled() {
        assert_eq!(count("excludeReturnFromLambda: true\nexcludeLabeled: false", EXPLICIT_LABEL), 0);
    }

    #[test]
    fn should_ignore_scoped_assignments() {
        let code = r#"
            open class A {
                var data: ByteArray = ByteArray(0)
            }

            class B: A() {
                fun test(): ByteArray? {
                    val data = data
                    if (data.isEmpty()) return null
                    if (data.contains(-1)) return null
                    if (data.contains(-2)) return null
                    if (data.contains(-3)) return null
                    return data

                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true\nmax: 1", code), 0);
    }

    #[test]
    fn should_ignore_multiple_scoped_assignments() {
        let code = r#"
            open class A {
                var data: ByteArray = ByteArray(0)
                var data2: ByteArray = ByteArray(0)
                var data3: ByteArray = ByteArray(0)
            }

            class B: A() {
                fun test(): ByteArray? {
                    val data = data
                    if (data.isEmpty()) return null
                    if (data.contains(-1)) return null
                    if (data.contains(-2)) return null
                    if (data.contains(-3)) return null
                    val data2 = data2
                    if (data2.isEmpty()) return null
                    if (data2.contains(-1)) return null
                    if (data2.contains(-2)) return null
                    if (data2.contains(-3)) return null
                    val data3 = data3
                    if (data3.isEmpty()) return null
                    if (data3.contains(-1)) return null
                    if (data3.contains(-2)) return null
                    if (data3.contains(-3)) return null
                    return data

                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true\nmax: 1", code), 0);
    }

    #[test]
    fn should_ignore_local_variable_declarations_that_dont_use_the_same_name() {
        let code = r#"
            open class A {
                var data: ByteArray = ByteArray(0)
            }

            class B: A() {
                fun test(): ByteArray? {
                    val data1 = data
                    if (data1.isEmpty()) return null
                    if (data1.contains(-1)) return null
                    if (data1.contains(-2)) return null
                    if (data1.contains(-3)) return null
                    return data1

                }
            }
        "#;
        assert_eq!(count("excludeGuardClauses: true\nmax: 1", code), 0);
    }
}
