//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnreachableCode.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::config::Config;
use crate::psi::is_expression;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnreachableCode",
            rule_set: "potential-bugs",
            description: "Unreachable code detected. This code should be removed.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnreachableCode { meta: meta.clone() }),
    }
}

struct UnreachableCode {
    meta: RuleMeta,
}

impl Rule for UnreachableCode {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    /// `visitExpression`: expressions with an `UNREACHABLE_CODE` or `USELESS_ELVIS` diagnostic
    /// (iterated through the diagnostics, which are few).
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let mut nodes: Vec<_> = sem
            .diagnostics()
            .iter()
            .filter(|d| matches!(d.factory, "UNREACHABLE_CODE" | "USELESS_ELVIS") && is_expression(ctx.tree.kind(d.node)))
            .map(|d| d.node)
            .collect();
        nodes.dedup();
        for n in nodes {
            ctx.report(n, "This expression is unreachable code which should either be used or removed.");
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnreachableCodeSpec.kt
//
#[cfg(test)]
mod tests {
    use crate::typed_case;

    typed_case!(reports_unreachable_code_after_return, "", "fun f(i: Int) {\n    if (i == 0) {\n        return\n        println()\n    }\n}", 1);
    typed_case!(reports_unreachable_code_after_return_in_lambda, "", "fun f(s: String): Boolean {\n    s.let {\n        return it.length < 3\n        println()\n    }\n    return false\n}", 2);
    typed_case!(
        reports_unreachable_code_after_return_with_label,
        "",
        "fun f(ints: List<Int>): List<Int> {\n    return ints.map f@{\n        if (it == 0) {\n            return@f 0\n            println()\n        }\n        return@f 1\n    }\n}",
        1
    );
    typed_case!(reports_unreachable_code_after_throwing_an_exception, "", "fun f(i: Int) {\n    if (i == 0) {\n        throw IllegalArgumentException()\n        println()\n    }\n}", 1);
    typed_case!(
        reports_unreachable_code_after_break_and_continue,
        "",
        "fun f() {\n    for (i in 1..2) {\n        break\n        println()\n    }\n    for (i in 1..2) {\n        continue\n        println()\n    }\n}",
        2
    );
    // kotlinc 2.3.21 -Wextra: "unreachable code" on the outer jumps.
    typed_case!(reports_jump_whose_argument_always_jumps, "", r#"fun validate(groups: List<List<Int>>): List<Int> {
    return groups.flatMap { group ->
        if (group.isEmpty()) {
            return@flatMap return emptyList()
        }
        group
    }
}"#, 1);
    typed_case!(reports_throw_of_throw_in_lambda, "", r#"fun <T> t(f: (Int) -> T): T = f(1)
val x = t { it.toString().toIntOrNull() ?: throw throw IllegalStateException() }"#, 1);
    typed_case!(reports_return_of_when_whose_branches_return, "", r#"sealed interface D
class V1(val n: Int) : D
class V2(val n: Int) : D
fun provide(d: D): List<String> {
    return when (d) {
        is V1 -> {
            return if (d.n > 0) listOf("a") else emptyList()
        }
        is V2 -> {
            return emptyList()
        }
    }
}"#, 1);
    typed_case!(
        does_not_report_reachable_code_after_conditional_return_with_label,
        "",
        "fun f(ints: List<Int>) {\n    ints.forEach {\n        if (it == 0) return@forEach\n        println()\n    }\n}",
        0
    );
    typed_case!(does_not_report_reachable_code_after_if, "", "fun f(i: Int) {\n    if (i == 0) {\n        println()\n    }\n    throw IllegalArgumentException()\n}", 0);
    typed_case!(
        does_not_report_reachable_code_in_if_body,
        "",
        "fun f(i: Int) {\n    if (i == 0) {\n        println(i)\n        throw IllegalArgumentException()\n    }\n    println()\n}",
        0
    );
    typed_case!(
        reports_unreachable_code_after_if_expression,
        "",
        "fun test(b: Boolean): Int {\n    if (b) {\n        return 1\n    } else {\n        return 2\n    }\n    return 0\n}",
        1
    );
    typed_case!(
        reports_unreachable_code_after_when_expression,
        "",
        "enum class E { A, B }\n\nfun test(e: E): Int {\n    when (e) {\n        E.A -> return 1\n        E.B -> return 2\n    }\n    return 0\n}",
        1
    );
    typed_case!(
        reports_unreachable_code_after_try_expression,
        "",
        "fun test(): Int {\n    try {\n        return 1\n    } catch (e: Exception) {\n        throw e\n    }\n    return 0\n}",
        1
    );
    typed_case!(reports_unreachable_code_after_elvis, "", "fun test() {\n    val a = 2 ?: run {\n        3\n    }\n}", 1);
}
