//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/EqualsNullCall.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Equals() method is called with null as parameter. Consider using == to compare to null.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EqualsNullCall",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(EqualsNullCall { meta: meta.clone() }),
    }
}

struct EqualsNullCall {
    meta: RuleMeta,
}

impl Rule for EqualsNullCall {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // detekt does not visit the children of a reported call.
        let mut reported_subtree_end = 0;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if call.0 < reported_subtree_end {
                continue;
            }
            let is_equals = t.callee_expression(call).is_some_and(|c| t.node_text(c) == "equals");
            if is_equals && matches!(t.value_arguments(call).as_slice(), [arg] if t.node_text(*arg) == "null") {
                ctx.report(call, DESCRIPTION);
                reported_subtree_end = t.node(call).subtree_end;
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/EqualsNullCallSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn reports_equals_call_with_null_as_parameter() {
        let code = trim_indent(
            r#"
            fun x(a: String) {
                a.equals(null)
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn reports_nested_equals_call_with_null_as_parameter() {
        let code = trim_indent(
            r#"
            fun x(a: String, b: String) {
                a.equals(b.equals(null))
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_report_equals_call_with_parameter_of_type_string() {
        let code = trim_indent(
            r#"
            fun x(a: String, b: String) {
                a.equals(b)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
