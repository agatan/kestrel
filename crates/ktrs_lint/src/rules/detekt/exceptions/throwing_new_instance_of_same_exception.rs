//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ThrowingNewInstanceOfSameException.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{catch_body, catch_parameter, nodes_in, thrown_expression};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Avoid catch blocks that rethrow a caught exception wrapped inside a new instance of the same exception.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThrowingNewInstanceOfSameException",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ThrowingNewInstanceOfSameException { meta: meta.clone() }),
    }
}

struct ThrowingNewInstanceOfSameException {
    meta: RuleMeta,
}

impl Rule for ThrowingNewInstanceOfSameException {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &catch in ctx.nodes(CATCH) {
            let Some(body) = catch_body(t, catch) else { continue };
            let param = catch_parameter(t, catch);
            let parameter_name = param.and_then(|p| t.name(p));
            let type_reference = param.and_then(|p| t.type_reference(p)).map(|tr| t.node_text(tr));
            let violation = nodes_in(ctx, THROW, body).iter().copied().find(|&throw| {
                let Some(call) = thrown_expression(t, throw).filter(|e| t.kind(*e) == CALL_EXPRESSION) else { return false };
                let creates_same_type = t.callee_expression(call).map(|c| t.node_text(c)) == type_reference;
                let args = t.value_arguments(call);
                creates_same_type && args.len() == 1 && Some(t.node_text(args[0])) == parameter_name
            });
            if let Some(throw) = violation {
                ctx.report(throw, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ThrowingNewInstanceOfSameExceptionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn a_catch_block_which_rethrows_a_new_instance_of_the_caught_exception_should_report() {
        let code = trim_indent(
            r#"
            fun x() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalStateException(e)
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn a_catch_block_which_rethrows_a_new_instance_of_another_exception_should_not_report() {
        let code = trim_indent(
            r#"
            fun x() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalArgumentException(e)
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn catch_block_throwing_same_exception_without_wrapping_should_not_report() {
        let code = trim_indent(
            r#"
            fun x() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalStateException()
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
