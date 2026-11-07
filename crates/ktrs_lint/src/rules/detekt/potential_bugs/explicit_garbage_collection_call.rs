//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/ExplicitGarbageCollectionCall.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::call_receiver_expression;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExplicitGarbageCollectionCall",
            rule_set: "potential-bugs",
            description: "Don't try to be smarter than the JVM. Your code should work independently whether the garbage \
                collector is disabled or not. If you face memory issues, \
                try tuning the JVM options instead of relying on code itself.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ExplicitGarbageCollectionCall { meta: meta.clone() }),
    }
}

struct ExplicitGarbageCollectionCall {
    meta: RuleMeta,
}

impl Rule for ExplicitGarbageCollectionCall {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            // `getCallNameExpression()`: the callee if it is a simple name.
            let Some(name) = t.callee_expression(call).filter(|c| t.kind(*c) == REFERENCE_EXPRESSION) else { continue };
            if !matches!(t.node_text(name), "gc" | "runFinalization") {
                continue;
            }
            let Some(receiver) = call_receiver_expression(t, call) else { continue };
            let receiver_text = t.node_text(receiver);
            if matches!(receiver_text, "System" | "Runtime.getRuntime()") {
                ctx.report(call, format!("An explicit call to the Garbage Collector as in {receiver_text} should not be made."));
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/ExplicitGarbageCollectionCallSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    #[test]
    fn reports_garbage_collector_calls() {
        let code = trim_indent(
            r#"
            fun f() {
                System.gc()
                Runtime.getRuntime().gc()
                System.runFinalization()
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(
            messages(&findings),
            [
                "An explicit call to the Garbage Collector as in System should not be made.",
                "An explicit call to the Garbage Collector as in Runtime.getRuntime() should not be made.",
                "An explicit call to the Garbage Collector as in System should not be made.",
            ]
        );
    }
}
