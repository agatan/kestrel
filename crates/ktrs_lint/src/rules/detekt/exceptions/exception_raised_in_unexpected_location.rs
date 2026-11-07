//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ExceptionRaisedInUnexpectedLocation.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{nodes_in, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "This method is not expected to throw exceptions. This can cause weird behavior.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExceptionRaisedInUnexpectedLocation",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ExceptionRaisedInUnexpectedLocation {
                meta: meta.clone(),
                method_names: config.str_list_or("methodNames", &["equals", "finalize", "hashCode", "toString"]),
            })
        },
    }
}

struct ExceptionRaisedInUnexpectedLocation {
    meta: RuleMeta,
    method_names: Vec<String>,
}

impl Rule for ExceptionRaisedInUnexpectedLocation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            let Some(name) = t.name(f) else { continue };
            if !self.method_names.iter().any(|m| m == name) {
                continue;
            }
            if t.body_expression(f).is_some_and(|b| !nodes_in(ctx, THROW, b).is_empty()) {
                report_at_name(ctx, f, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ExceptionRaisedInUnexpectedLocationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    #[test]
    fn reports_methods_raising_an_unexpected_exception() {
        let code = trim_indent(
            r#"
            open class ExceptionRaisedInMethods {

                // reports 1 - method should not throw an exception
                override fun toString(): String {
                    throw IllegalStateException()
                }

                // reports 1 - method should not throw an exception
                override fun hashCode(): Int {
                    throw IllegalStateException()
                }

                // reports 1 - method should not throw an exception
                override fun equals(other: Any?): Boolean {
                    throw IllegalStateException()
                }

                // reports 1 - method should not throw an exception
                @Suppress("ConstantConditionIf", "RedundantSuppression")
                protected fun finalize() {
                    if (true) {
                        throw IllegalStateException()
                    }
                }
            }

            @Suppress("EqualsOrHashCode", "RedundantSuppression")
            object ExceptionRaisedInMethodsObject {

                // reports 1 - method should not throw an exception
                override fun equals(other: Any?): Boolean {
                    throw IllegalStateException()
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 5);
    }

    #[test]
    fn does_not_report_methods_raising_no_exception() {
        let code = trim_indent(
            r#"
            @Suppress("RedundantOverride", "RedundantSuppression")
            open class NoExceptionRaisedInMethods {

                init {
                    throw IllegalStateException()
                }

                override fun toString(): String {
                    return super.toString()
                }

                override fun hashCode(): Int {
                    return super.hashCode()
                }

                override fun equals(other: Any?): Boolean {
                    return super.equals(other)
                }

                companion object {
                    init {
                        throw IllegalStateException()
                    }
                }

                fun doSomeEqualsComparison() {
                    throw IllegalStateException()
                }

                protected fun finalize() {
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_the_configured_method() {
        let code = trim_indent(
            r#"
                fun toDo() {
                    throw IllegalStateException()
                }
            "#,
        );
        assert_eq!(lint_with(super::provider(), "methodNames: ['toDo', 'todo2']", &code).len(), 1);
    }
}
