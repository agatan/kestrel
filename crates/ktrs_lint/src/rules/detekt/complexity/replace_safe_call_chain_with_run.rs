//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/ReplaceSafeCallChainWithRun.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ReplaceSafeCallChainWithRun",
            rule_set: "complexity",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(ReplaceSafeCallChainWithRun {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct ReplaceSafeCallChainWithRun {
    meta: RuleMeta,
    config: Config,
}
impl Rule for ReplaceSafeCallChainWithRun {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let _ = config;
        for &e in ctx.nodes(SAFE_ACCESS_EXPRESSION) {
            if t.parent(e)
                .is_some_and(|p| t.kind(p) == SAFE_ACCESS_EXPRESSION)
            {
                continue;
            }
            let mut receiver = t.receiver_expression(e);
            let mut count = 0;
            while let Some(r) = receiver.filter(|r| t.kind(*r) == SAFE_ACCESS_EXPRESSION) {
                if sem
                    .call(r)
                    .and_then(|c| c.return_type())
                    .is_some_and(|ty| ty.can_be_null())
                {
                    break;
                }
                count += 1;
                receiver = t.receiver_expression(r);
            }
            if count >= 1 {
                ctx.report(e, DESCRIPTION)
            }
        }
    }
}

const DESCRIPTION: &str =
    "Chains of safe calls on non-nullable types can be surrounded with `run {}`.";

// Port of upstream ReplaceSafeCallChainWithRunSpec.kt.
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        reports_long_chain_of_unnecessary_safe_qualified_expressions,
        "",
        r###"
            val x: String? = "string"
            
            val y = x
                ?.asSequence()
                ?.map { it }
                ?.distinctBy { it }
                ?.iterator()
                ?.forEach(::println)
        "###,
        1
    );
    typed_case!(
        reports_short_chain_of_unnecessary_safe_qualified_expressions,
        "",
        r###"
            val x: String? = "string"
            
            val y = x
                ?.asSequence()
                ?.map { it }
        "###,
        1
    );
    typed_case!(
        does_not_report_a_safe_call_chain_which_is_too_short_to_benefit,
        "",
        r###"
            val x: String? = "string"
            
            val y = x
                ?.asSequence()
        "###,
        0
    );
    typed_case!(
        does_not_report_a_safe_call_chain_on_left_side_of_assignment,
        "",
        r###"
            class Something {
                var element: Element? = null
            }
            
            class Element(var list: List<String>?)
            
            val z: Something? = Something()
            
            fun modifyList() {
                z?.element?.list = listOf("strings")
            }
        "###,
        0
    );
    typed_case!(
        issue_7849_does_not_report_a_safe_call_chain_on_platform_type,
        "",
        r###"
            fun test() = System.getProperty("propertyName")
                ?.codePoints()
                ?.filter { true }
                ?.map { it }
                ?.allMatch { false }
        "###,
        0
    );
}
