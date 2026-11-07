//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ThrowingExceptionsWithoutMessageOrCause.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "A call to the default constructor of an exception was detected. \
Instead one of the constructor overloads should be called. \
This allows to provide more meaningful exceptions.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThrowingExceptionsWithoutMessageOrCause",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ThrowingExceptionsWithoutMessageOrCause {
                meta: meta.clone(),
                exceptions: config.str_list_or(
                    "exceptions",
                    &[
                        "ArrayIndexOutOfBoundsException",
                        "Exception",
                        "IllegalArgumentException",
                        "IllegalMonitorStateException",
                        "IllegalStateException",
                        "IndexOutOfBoundsException",
                        "NullPointerException",
                        "RuntimeException",
                        "Throwable",
                    ],
                ),
            })
        },
    }
}

struct ThrowingExceptionsWithoutMessageOrCause {
    meta: RuleMeta,
    exceptions: Vec<String>,
}

impl Rule for ThrowingExceptionsWithoutMessageOrCause {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(callee) = t.callee_expression(call) else { continue };
            let callee_text = t.node_text(callee);
            if self.exceptions.iter().any(|e| e == callee_text) && t.value_arguments(call).is_empty() {
                ctx.report(call, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ThrowingExceptionsWithoutMessageOrCauseSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, trim_indent};

    const CONFIG: &str = "exceptions: ['IllegalArgumentException']";

    const CODE: &str = r#"
        fun x() {
            IllegalArgumentException(IllegalArgumentException())
            IllegalArgumentException("foo")
            throw IllegalArgumentException()
        }
    "#;

    #[test]
    fn reports_calls_to_the_default_constructor() {
        assert_eq!(lint_with(super::provider(), CONFIG, &trim_indent(CODE)).len(), 2);
    }

    #[test]
    fn does_not_report_calls_to_the_default_constructor_with_empty_configuration() {
        assert!(lint_with(super::provider(), "exceptions: []", &trim_indent(CODE)).is_empty());
    }

    #[test]
    fn a_test_code_which_asserts_an_exception_does_not_report_a_call_to_this_exception() {
        let code = trim_indent(
            r#"
            fun test() {
                org.assertj.core.api.Assertions.assertThatIllegalArgumentException().isThrownBy { println() }
            }
            "#,
        );
        assert!(lint_with(super::provider(), CONFIG, &code).is_empty());
    }

    #[test]
    fn dont_raise_an_issue_when_only_matches_ignoring_cases() {
        let code = trim_indent(
            r#"
            fun illegalArgumentException() {
                // no-op
            }

            fun test() {
                illegalArgumentException()
            }
            "#,
        );
        assert!(lint_with(super::provider(), CONFIG, &code).is_empty());
    }
}
