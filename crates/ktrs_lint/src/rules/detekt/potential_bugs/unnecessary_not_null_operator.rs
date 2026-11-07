//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnnecessaryNotNullOperator.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryNotNullOperator",
            rule_set: "potential-bugs",
            description: "Unnecessary not-null unary operator (!!) detected.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryNotNullOperator { meta: meta.clone() }),
    }
}

struct UnnecessaryNotNullOperator {
    meta: RuleMeta,
}

impl Rule for UnnecessaryNotNullOperator {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &e in ctx.nodes(POSTFIX_EXPRESSION) {
            if t.operation_token(e) != Some(EXCLEXCL) {
                continue;
            }
            if sem.diagnostics_on(e).any(|d| d.factory == "UNNECESSARY_NOT_NULL_ASSERTION") {
                let text = t.node_text(e);
                ctx.report(e, format!("{text} contains an unnecessary not-null (!!) operators"));
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnnecessaryNotNullOperatorSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_typed, text_locations, trim_indent};

    fn locations(code: &str) -> Option<Vec<(u32, u32)>> {
        lint_typed(super::provider(), "", &trim_indent(code)).map(|i| text_locations(&i))
    }

    #[test]
    fn reports_a_simple_not_null_operator_usage() {
        let Some(l) = locations("val a = 1\nval b = a!!") else { return };
        assert_eq!(l, vec![(18, 21)]);
    }

    #[test]
    fn reports_a_chained_not_null_operator_usage() {
        let Some(l) = locations("val a = 1\nval b = a!!.plus(42)") else { return };
        assert_eq!(l, vec![(18, 21)]);
    }

    #[test]
    fn reports_multiple_chained_not_null_operator_usage() {
        let Some(l) = locations("val a = 1\nval b = a!!.plus(42)!!") else { return };
        assert_eq!(l, vec![(18, 21), (18, 32)]);
    }

    #[test]
    fn does_not_report_a_simple_not_null_operator_usage_on_nullable_type() {
        let Some(l) = locations("val a : Int? = 1\nval b = a!!") else { return };
        assert!(l.is_empty());
    }
}
