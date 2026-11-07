//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/UnnecessaryTemporaryInstantiation.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Avoid temporary objects when converting primitive types to `String`.";
const TYPES: [&str; 7] = ["Boolean", "Byte", "Short", "Integer", "Long", "Float", "Double"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryTemporaryInstantiation",
            rule_set: "performance",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryTemporaryInstantiation { meta: meta.clone() }),
    }
}

struct UnnecessaryTemporaryInstantiation {
    meta: RuleMeta,
}

impl Rule for UnnecessaryTemporaryInstantiation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            // detekt's `visitCallExpression` does not call `super`, so calls nested in another
            // call (arguments, lambdas) are never visited.
            if t.strict_parent_of_kinds(call, &[CALL_EXPRESSION]).is_some() {
                continue;
            }
            let is_wrapper_type = t.callee_expression(call).is_some_and(|c| TYPES.contains(&t.node_text(c)));
            // `nextSibling?.nextSibling?.text == "toString()"` (raw siblings: `.` then the selector).
            if is_wrapper_type && t.next_sibling(call).and_then(|s| t.next_sibling(s)).is_some_and(|s| t.node_text(s) == "toString()") {
                ctx.report(call, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/UnnecessaryTemporaryInstantiationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::lint;

    #[test]
    fn temporary_instantiation_for_conversion() {
        assert_eq!(lint(super::provider(), "val i = Integer(1).toString()").len(), 1);
    }

    #[test]
    fn right_conversion_without_instantiation() {
        assert!(lint(super::provider(), "val i = Integer.toString(1)").is_empty());
    }

    #[test]
    fn calls_nested_in_a_call_are_not_visited() {
        assert!(lint(super::provider(), "val i = foo(Integer(1).toString())").is_empty());
    }
}
