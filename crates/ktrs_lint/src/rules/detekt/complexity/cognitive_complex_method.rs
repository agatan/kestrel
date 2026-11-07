//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/CognitiveComplexMethod.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use super::metrics::cognitive_complexity::calculate;
use super::{name_as_safe_name, outermost_functions, report_at_name};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CognitiveComplexMethod",
            rule_set: "complexity",
            description: "Prefer splitting up complex methods into smaller, easier to understand methods.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(CognitiveComplexMethod { meta: meta.clone(), allowed_complexity: config.int_or("allowedComplexity", 15) })
        },
    }
}

struct CognitiveComplexMethod {
    meta: RuleMeta,
    allowed_complexity: i64,
}

impl Rule for CognitiveComplexMethod {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for f in outermost_functions(ctx) {
            let complexity = calculate(t, f);
            if complexity as i64 > self.allowed_complexity {
                let msg = format!(
                    "The function {} appears to be too complex based on Cognitive Complexity (complexity: {complexity}). Defined maximum allowed complexity for methods is set to '{}'",
                    name_as_safe_name(ctx, f),
                    self.allowed_complexity
                );
                report_at_name(ctx, f, msg);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/CognitiveComplexMethodSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, starts, trim_indent};

    const CONFIG: &str = "allowedComplexity: 1";

    #[test]
    fn should_report_complex_function_exceeding_the_allowed_complexity() {
        let code = trim_indent(
            r#"
            fun sumOfPrimes(max: Int): Int { // total cognitive complexity is 7
                var total = 0
                next@ for (i in 1..max) { // +1
                    for (j in 2 until i) { // +1 +1
                        if (i % j == 0) { // +1 +2
                            continue@next // +1
                        }
                    }
                    println(i)
                    total++
                }
                return total
            }
            "#,
        );
        assert_eq!(starts(&lint_with(super::provider(), CONFIG, &code)), vec![(1, 5)]);
    }

    #[test]
    fn should_not_report_function_that_has_exactly_the_allowed_complexity() {
        let code = trim_indent(
            r#"
            fun divide(a: Int, b: Int): Int { // total cognitive complexity is 1
                if(b != 0) {
                    return a / b
                }
                return 0
            }
            "#,
        );
        assert!(lint_with(super::provider(), CONFIG, &code).is_empty());
    }

    #[test]
    fn should_not_report_function_that_has_less_than_the_allowed_complexity() {
        let code = trim_indent(
            r#"
            fun add(a: Int, b: Int): Int { // total cognitive complexity is 0
                return a + b
            }
            "#,
        );
        assert!(lint_with(super::provider(), CONFIG, &code).is_empty());
    }
}
