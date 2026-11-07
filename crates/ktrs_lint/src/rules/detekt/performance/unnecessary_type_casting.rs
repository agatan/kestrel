//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/UnnecessaryTypeCasting.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryTypeCasting",
            rule_set: "performance",
            description: "Unnecessary type casting is found. Consider using type checking.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryTypeCasting { meta: meta.clone() }),
    }
}

struct UnnecessaryTypeCasting {
    meta: RuleMeta,
}

impl Rule for UnnecessaryTypeCasting {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &cast in ctx.nodes(BINARY_WITH_TYPE) {
            if t.operation_token(cast) != Some(AS_SAFE) {
                continue;
            }
            // `x as? T != null` / `null != x as? T`: the cast is an operand of a `!=` null check.
            let Some(parent) = t.parent(cast).filter(|p| t.kind(*p) == BINARY_EXPRESSION) else { continue };
            if t.operation_token(parent) != Some(EXCLEQ) {
                continue;
            }
            let is_null = |e: Option<_>| e.is_some_and(|e| t.node_text(e) == "null");
            if !is_null(t.binary_right(parent)) && !is_null(t.binary_left(parent)) {
                continue;
            }
            let Some(op) = t.operation_reference(cast) else { continue };
            ctx.report(op, "Unnecessary type casting, which can cause perf issues. Use type checking instead.");
        }
    }
}

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/UnnecessaryTypeCastingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_unnecessary_type_casting_instead_of_type_checking() {
        let code = r#"
            fun foo() {
                val objList: List<Any> = emptyList()
                objList.any { it as? String != null }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_unnecessary_type_casting_with_null_checking_on_left_side() {
        let code = r#"
            fun foo() {
                val objList: List<Any> = emptyList()
                objList.any { null != it as? String }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_type_checking() {
        let code = r#"
            fun foo() {
                val objList: List<Any> = emptyList()
                objList.any { it is String }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_used_type_casting() {
        let code = r#"
            fun foo() {
                val objList: List<Any> = emptyList()
                objList.any { it as? String != "foo" }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_used_type_casting_with_equal_op() {
        let code = r#"
            fun foo() {
                val objList: List<Any> = emptyList()
                objList.any { "foo" == it as? String }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_type_casting_when_stored_in_variable() {
        let code = r#"
            fun foo(any: Any) {
                val castResult = any as? String
                print(castResult)
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_unsafe_type_casting() {
        let code = r#"
            fun foo() {
                val objList: List<Any> = emptyList()
                objList.any { it as String != null }
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
