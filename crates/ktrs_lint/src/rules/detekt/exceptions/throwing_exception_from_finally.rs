//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ThrowingExceptionFromFinally.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::nodes_in;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Do not throw an exception within a finally statement. This can discard exceptions and is confusing.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThrowingExceptionFromFinally",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ThrowingExceptionFromFinally { meta: meta.clone() }),
    }
}

struct ThrowingExceptionFromFinally {
    meta: RuleMeta,
}

impl Rule for ThrowingExceptionFromFinally {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // Like detekt, a throw inside nested finally blocks is reported once per enclosing finally.
        for &finally in ctx.nodes(FINALLY) {
            let Some(block) = t.first_child_of_kind(finally, BLOCK) else { continue };
            for &throw in nodes_in(ctx, THROW, block) {
                ctx.report(throw, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ThrowingExceptionFromFinallySpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn should_report_a_throw_expression() {
        let code = trim_indent(
            r#"
            fun x() {
                try {
                } finally {
                    if (1 == 1) {
                        throw IllegalArgumentException()
                    }
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn should_report_a_nested_throw_expression() {
        let code = trim_indent(
            r#"
            fun x() {
                try {
                } finally {
                    throw IllegalArgumentException()
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn should_not_report_a_finally_expression_without_a_throw_expression() {
        let code = trim_indent(
            r#"
            fun x() {
                try {
                } finally {
                    println()
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
