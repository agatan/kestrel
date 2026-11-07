//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/TooGenericExceptionThrown.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util::thrown_expression;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TooGenericExceptionThrown",
            rule_set: "exceptions",
            description: "The thrown exception is too generic. Prefer throwing project specific exceptions to handle error cases.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(TooGenericExceptionThrown {
                meta: meta.clone(),
                exception_names: config.str_list_or("exceptionNames", &["Error", "Exception", "RuntimeException", "Throwable"]),
            })
        },
    }
}

struct TooGenericExceptionThrown {
    meta: RuleMeta,
    exception_names: Vec<String>,
}

/// psiUtil `KtElement.referenceExpression()`: the callee of a call, or the expression itself,
/// if it is a `KtReferenceExpression`.
fn reference_expression(t: &SyntaxTree, expr: NodeId) -> Option<NodeId> {
    let e = if t.kind(expr) == CALL_EXPRESSION { t.callee_expression(expr)? } else { expr };
    matches!(
        t.kind(e),
        REFERENCE_EXPRESSION
            | OPERATION_REFERENCE
            | LABEL
            | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION
            | CALL_EXPRESSION
            | ARRAY_ACCESS_EXPRESSION
            | COLLECTION_LITERAL_EXPRESSION
    )
    .then_some(e)
}

impl Rule for TooGenericExceptionThrown {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &throw in ctx.nodes(THROW) {
            let Some(reference) = thrown_expression(t, throw).and_then(|e| reference_expression(t, e)) else { continue };
            let text = t.node_text(reference);
            if self.exception_names.iter().any(|n| n == text) {
                ctx.report(
                    throw,
                    format!("{text} is a too generic Exception. Prefer throwing specific exceptions that indicate a specific error case."),
                );
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/TooGenericExceptionThrownSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    const CODE: &str = r#"
        fun main() {
            try {
                throw Throwable()
            } catch (e: ArrayIndexOutOfBoundsException) {
                throw Error()
            } catch (e: Error) {
                throw Exception()
            } catch (e: Exception) {
            } catch (e: IllegalMonitorStateException) {
            } catch (e: IndexOutOfBoundsException) {
                throw RuntimeException()
            } catch (e: Throwable) {
            } catch (e: RuntimeException) {
                throw NullPointerException()
            } catch (e: NullPointerException) {
            }
        }
    "#;

    #[test]
    fn should_report_exception_name() {
        for name in ["Error", "Exception", "Throwable", "RuntimeException"] {
            let findings = lint_with(super::provider(), &format!("exceptionNames: ['{name}']"), &trim_indent(CODE));
            assert_eq!(
                messages(&findings),
                [format!("{name} is a too generic Exception. Prefer throwing specific exceptions that indicate a specific error case.")]
            );
        }
    }

    #[test]
    fn should_not_report_thrown_exceptions() {
        assert!(lint_with(super::provider(), "exceptionNames: ['MyException', 'Bar']", &trim_indent(CODE)).is_empty());
    }

    #[test]
    fn should_not_report_caught_exceptions() {
        let code = trim_indent(
            r#"
            fun f() {
                try {
                    throw Throwable()
                } catch (caught: Exception) {
                    throw Error()
                }
            }
            "#,
        );
        assert!(lint_with(super::provider(), "exceptionNames: ['Exception']", &code).is_empty());
    }

    #[test]
    fn should_not_report_initialize_exceptions() {
        assert!(lint_with(super::provider(), "exceptionNames: ['Exception']", "fun f() { val ex = Exception() }").is_empty());
    }

    #[test]
    fn should_not_report_any() {
        assert!(lint_with(super::provider(), "exceptionNames: []", &trim_indent(CODE)).is_empty());
    }
}
