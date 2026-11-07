//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/AvoidReferentialEquality.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;
use crate::rules::detekt::style::util_part1::path_glob_to_regex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AvoidReferentialEquality",
            rule_set: "potential-bugs",
            description: "Avoid using referential equality and prefer to use referential equality checks instead.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let forbidden_type_patterns =
                config.str_list_or("forbiddenTypePatterns", &["kotlin.String"]).iter().map(|g| path_glob_to_regex(meta, "forbiddenTypePatterns", g)).collect();
            Box::new(AvoidReferentialEquality { meta: meta.clone(), forbidden_type_patterns })
        },
    }
}

struct AvoidReferentialEquality {
    meta: RuleMeta,
    forbidden_type_patterns: Vec<JavaRegex>,
}

impl Rule for AvoidReferentialEquality {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &e in ctx.nodes(BINARY_EXPRESSION) {
            if !matches!(t.operation_token(e), Some(EQEQEQ | EXCLEQEQEQ)) {
                continue;
            }
            // `expressionType?.symbol?.classId`.
            let Some(fq) = t.binary_left(e).and_then(|l| sem.expression_type(l)).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { continue };
            if self.forbidden_type_patterns.iter().any(|p| p.matches(&fq)) {
                ctx.report(e, "Checking referential equality may lead to unwanted results.");
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/AvoidReferentialEqualitySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_usage_of_for_strings, "", r#"val s = "a string"
val b = s === "something"
fun f(other: String) = s === other
fun g(other: String) = if (s === other) 1 else 2"#, 3);
    typed_case!(reports_usage_of_with_nullable, "", r#"var s: String? = "a string"
val b1 = s === "something"
val b2 = "something" === s
fun f(other: String) = s === other
fun g(other: String?) = s === other"#, 4);
    typed_case!(reports_usage_of_for_strings_2, "", r#"var s: String = "a string"
val b = s !== "something""#, 1);
    typed_case!(ignores_usage_of_for_non_strings, "", r#"val i = 42
val l = 99L
val c = 'a'
val b = i === 1 || l === 100L || c === 'b'"#, 0);
    typed_case!(ignores_usage_of_for_strings, "", r#"val s = "a string"
val b = s == "something"
fun f(other: String) = s == other
fun g(other: String) = if (s == other) 1 else 2"#, 0);
    typed_case!(ignores_usage_of_with_generic_parameters, "", r#"fun <T : Any> same(one: T, two: T): Boolean = one === two
val b = same("this", "that")"#, 0);
    typed_case!(reports_usage_of_for_strings_2_2, "forbiddenTypePatterns: ['*']", r#"val s = "a string"
val i = 1
val list = listOf(1)
val b = s === "other" || i === 42 || list === listOf(2)"#, 3);
    typed_case!(reports_usage_of, "forbiddenTypePatterns: ['kotlin.collections.*List']", r#"val listA = listOf(1)
val listB = listOf(1)
val mutableList = mutableListOf(1)
val b = listOf(2) === listA || listA === listB || mutableList === mutableListOf(2)"#, 3);
    typed_case!(ignores_usage_of, "forbiddenTypePatterns: ['kotlin.collections.*List']", r#"val listA = listOf(1)
val listB = listOf(1)
val mutableList = mutableListOf(1)
val b = listOf(2) == listA || listA == listB || mutableList == mutableListOf(2)"#, 0);

}
