//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnnecessarySafeCall.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessarySafeCall",
            rule_set: "potential-bugs",
            description: "Unnecessary safe call operator detected.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessarySafeCall { meta: meta.clone() }),
    }
}

struct UnnecessarySafeCall {
    meta: RuleMeta,
}

impl Rule for UnnecessarySafeCall {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        for &e in ctx.nodes(SAFE_ACCESS_EXPRESSION) {
            if sem.diagnostics_on(e).any(|d| d.factory == "UNNECESSARY_SAFE_CALL") {
                let text = ctx.tree.node_text(e);
                ctx.report(e, format!("{text} contains an unnecessary safe call operator"));
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnnecessarySafeCallSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_typed, text_locations, trim_indent};

    fn locations(code: &str) -> Option<Vec<(u32, u32)>> {
        lint_typed(super::provider(), "", &trim_indent(code)).map(|i| text_locations(&i))
    }

    #[test]
    fn reports_a_simple_safe_operator_usage() {
        let Some(l) = locations("fun test(s: String) {\n    val a = 1\n    val b = a?.toString()\n}") else { return };
        assert_eq!(l, vec![(48, 61)]);
    }

    #[test]
    fn reports_a_chained_safe_operator_usage() {
        let Some(l) = locations("fun test(s: String) {\n    val a = 1\n    val b = a?.plus(42)\n}") else { return };
        assert_eq!(l, vec![(48, 59)]);
    }

    #[test]
    fn reports_multiple_chained_safe_operator_usage() {
        let Some(l) = locations("fun test(s: String) {\n    val a = 1\n    val b = a?.plus(42)?.minus(24)\n}") else { return };
        assert_eq!(l, vec![(48, 59)]);
    }

    #[test]
    fn does_not_report_a_simple_safe_operator_usage_on_nullable_type() {
        let Some(l) = locations("fun test(s: String) {\n    val a : Int? = 1\n    val b = a?.plus(42)\n}") else { return };
        assert!(l.is_empty());
    }

    #[test]
    fn does_not_report_safe_calls_with_non_specified_types() {
        let Some(l) = locations("import com.sample.function.from.outside\n\nfun test(s: String) {\n    val a = outside()\n    val b = a?.plus(42)\n}") else { return };
        assert!(l.is_empty());
    }

    #[test]
    fn does_not_report_safe_calls_if_nullable_type_is_specified() {
        let Some(l) = locations("import com.sample.function.from.outside\n\nfun test(s: String) {\n    val a : Int? = outside()\n    val b = a?.plus(42)\n}") else { return };
        assert!(l.is_empty());
    }

    #[test]
    fn reports_safe_calls_if_non_nullable_type_is_specified() {
        let Some(l) = locations("import com.sample.function.from.outside\n\nfun test(s: String) {\n    val a : Int = outside()\n    val b = a?.plus(42)\n}") else { return };
        assert_eq!(l, vec![(103, 114)]);
    }
}
