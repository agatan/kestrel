//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/ForEachOnRange.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Using the forEach method on ranges has a heavy performance cost. Prefer using simple for loops.";
const RANGE_OPERATORS: [&str; 5] = ["..", "rangeTo", "downTo", "until", "..<"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ForEachOnRange",
            rule_set: "performance",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ForEachOnRange { meta: meta.clone() }),
    }
}

struct ForEachOnRange {
    meta: RuleMeta,
}

impl Rule for ForEachOnRange {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            // `getCallNameExpression()?.textMatches("forEach")`
            let is_for_each = t.callee_expression(call).is_some_and(|c| t.kind(c) == REFERENCE_EXPRESSION && t.node_text(c) == "forEach");
            if !is_for_each {
                continue;
            }
            // `KtSimpleNameExpression.getReceiverExpression()` of a callee: the receiver of the
            // qualified expression whose selector is this call.
            let Some(q) = t.parent(call).filter(|q| matches!(t.kind(*q), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)) else { continue };
            let Some(receiver) = t.receiver_expression(q).filter(|r| *r != call) else { continue };
            let for_expression = t.deparenthesize(receiver);
            if is_range_operators_chain_call(t, for_expression) {
                ctx.report(for_expression, DESCRIPTION);
            }
        }
    }
}

fn is_range_operators_chain_call(t: &SyntaxTree, mut expr: NodeId) -> bool {
    loop {
        if is_range_operator(t, expr) {
            return true;
        }
        let next = match t.kind(expr) {
            BINARY_EXPRESSION => t.binary_left(expr),
            DOT_QUALIFIED_EXPRESSION => t.receiver_expression(expr),
            _ => None,
        };
        match next {
            Some(n) => expr = t.deparenthesize(n),
            None => return false,
        }
    }
}

fn is_range_operator(t: &SyntaxTree, expr: NodeId) -> bool {
    let operator = match t.kind(expr) {
        BINARY_EXPRESSION => t.operation_reference(expr),
        DOT_QUALIFIED_EXPRESSION => {
            t.selector_expression(expr).filter(|s| t.kind(*s) == CALL_EXPRESSION).and_then(|s| t.callee_expression(s))
        }
        _ => None,
    };
    operator.is_some_and(|o| RANGE_OPERATORS.contains(&t.node_text(o)))
}

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/ForEachOnRangeSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn using_a_for_each_on_a_range_should_report_the_for_each_usage() {
        let code = r#"
            fun test() {
                (1..10).forEach {
                    println(it)
                }
                (1.rangeTo(10)).forEach {
                    println(it)
                }
                (1..<10).forEach {
                    println(it)
                }
                (1 until 10).forEach {
                    println(it)
                }
                (1.until(10)).forEach {
                    println(it)
                }
                ((1 until 10).reversed()).forEach {
                    println(it)
                }
                (10 downTo 1).forEach {
                    println(it)
                }
                (10.downTo(1)).forEach {
                    println(it)
                }
                (10 downTo 1 step 2).forEach {
                    println(it)
                }
                (10.downTo(1).step(2)).forEach {
                    println(it)
                }
                (10.downTo(1).step(2).reversed()).forEach {
                    println(it)
                }
                ((10 downTo 1 step 2).reversed()).forEach {
                    println(it)
                }
                ((10 downTo 1 step 2).reversed() step 2).forEach {
                    println(it)
                }
                (1..10).reversed().forEach {
                    println(it)
                }
                (1..10).reversed().step(2).forEach {
                    println(it)
                }
            }
        "#;
        assert_eq!(count(code), 15);
    }

    #[test]
    fn using_a_for_each_on_a_range_should_report_the_for_each_usage_for_other_type_ranges() {
        let code = r#"
            fun test() {
                (1L..10L).forEach {
                    println(it)
                }
                (1U..10U).forEach {
                    println(it)
                }
                ('0'..'9').forEach {
                    println(it)
                }
            }
        "#;
        assert_eq!(count(code), 3);
    }

    #[test]
    fn using_any_other_method_on_a_range_should_not_report_any_issues() {
        let code = r#"
            fun test() {
                (1..10).isEmpty()
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn using_a_for_each_on_a_list_should_not_report_any_issues() {
        let code = r#"
            fun test() {
                listOf(1, 2, 3).forEach {
                    println(it)
                }
                listOf(1, 2, 3).also { 1..10 }.forEach {
                    println(it)
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
