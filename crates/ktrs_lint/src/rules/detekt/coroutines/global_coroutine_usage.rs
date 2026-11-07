//! Port of detekt-rules-coroutines/src/main/kotlin/dev/detekt/rules/coroutines/GlobalCoroutineUsage.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const MESSAGE: &str = "This use of GlobalScope should be replaced by `CoroutineScope` or `coroutineScope`.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "GlobalCoroutineUsage",
            rule_set: "coroutines",
            description: "The usage of the `GlobalScope` instance is highly discouraged.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(GlobalCoroutineUsage { meta: meta.clone() }),
    }
}

struct GlobalCoroutineUsage {
    meta: RuleMeta,
}

impl Rule for GlobalCoroutineUsage {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &q in ctx.nodes(DOT_QUALIFIED_EXPRESSION) {
            let receiver_is_global_scope = t.receiver_expression(q).is_some_and(|r| t.node_text(r) == "GlobalScope");
            if receiver_is_global_scope && t.callee_expression_if_any(q).is_some_and(|c| matches!(t.node_text(c), "launch" | "async")) {
                ctx.report(q, MESSAGE);
            }
        }
    }
}

// Port of detekt-rules-coroutines/src/test/kotlin/dev/detekt/rules/coroutines/GlobalCoroutineUsageSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn report_global_scope_launch() {
        let code = trim_indent(
            r#"
            import kotlinx.coroutines.delay
            import kotlinx.coroutines.GlobalScope
            import kotlinx.coroutines.launch

            fun foo() {
                GlobalScope.launch { delay(1_000L) }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn report_global_scope_async() {
        let code = trim_indent(
            r#"
            import kotlinx.coroutines.async
            import kotlinx.coroutines.delay
            import kotlinx.coroutines.GlobalScope

            fun foo() {
                GlobalScope.async { delay(1_000L) }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn should_not_report_bar_global_scope() {
        let code = trim_indent(
            r#"
            import kotlinx.coroutines.CoroutineScope
            import kotlinx.coroutines.GlobalScope

            fun bar(scope: CoroutineScope) = Unit

            fun foo() {
                bar(GlobalScope)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_report_val_scope_global_scope() {
        let code = trim_indent(
            r#"
            import kotlinx.coroutines.CoroutineScope
            import kotlinx.coroutines.GlobalScope

            fun bar(scope: CoroutineScope) = Unit

            fun foo() {
                val scope = GlobalScope
                bar(scope)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
