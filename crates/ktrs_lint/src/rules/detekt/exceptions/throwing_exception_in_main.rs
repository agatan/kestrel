//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/ThrowingExceptionInMain.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{nodes_in, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "The main method should not throw an exception.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThrowingExceptionInMain",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ThrowingExceptionInMain { meta: meta.clone() }),
    }
}

struct ThrowingExceptionInMain {
    meta: RuleMeta,
}

impl Rule for ThrowingExceptionInMain {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            if t.is_main_function(f) && t.body_expression(f).is_some_and(|b| !nodes_in(ctx, THROW, b).is_empty()) {
                report_at_name(ctx, f, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/ThrowingExceptionInMainSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn reports_a_runnable_main_function_without_args_which_throws_an_exception() {
        assert_eq!(lint(super::provider(), "fun main() { throw IllegalArgumentException() }").len(), 1);
    }

    #[test]
    fn reports_a_runnable_main_function_with_array_args_which_throws_an_exception() {
        assert_eq!(lint(super::provider(), "fun main(args: Array<String>) { throw IllegalArgumentException() }").len(), 1);
    }

    #[test]
    fn reports_a_runnable_main_function_with_vararg_args_which_throws_an_exception() {
        assert_eq!(lint(super::provider(), "fun main(vararg args: String) { throw IllegalArgumentException() }").len(), 1);
    }

    #[test]
    fn reports_runnable_main_functions_with_jvm_static_annotation_which_throw_an_exception() {
        let code = trim_indent(
            r#"
            class A {
                companion object {
                    @JvmStatic
                    fun main(args: Array<String>) { throw IllegalArgumentException() }
                }
            }

            class B {
                companion object {
                    @kotlin.jvm.JvmStatic
                    fun main() { throw IllegalArgumentException() }
                }
            }

            object O {
                @JvmStatic
                fun main(args: Array<String>) { throw IllegalArgumentException() }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 3);
    }

    #[test]
    fn does_not_report_top_level_main_functions_with_a_wrong_signature() {
        let code = trim_indent(
            r#"
            private fun main(args: Array<String>) { throw IllegalArgumentException() }
            private fun main() { throw IllegalArgumentException() }
            fun mai() { throw IllegalArgumentException() }
            fun main(args: String) { throw IllegalArgumentException() }
            fun main(args: Array<String>, i: Int) { throw IllegalArgumentException() }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_top_level_main_functions_which_throw_no_exception() {
        let code = trim_indent(
            r#"
            fun main(args: Array<String>) { }
            fun main() { }
            fun mai() { }
            fun main(args: String) { }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_top_level_main_functions_with_expression_body_which_throw_no_exception() {
        let code = trim_indent(
            r#"
            fun main(args: Array<String>) = ""
            fun main() = Unit
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_main_functions_with_no_jvm_static_annotation_inside_a_class() {
        let code = trim_indent(
            r#"
            class A {
                fun main(args: Array<String>) { throw IllegalArgumentException() }

                companion object {
                    fun main(args: Array<String>) { throw IllegalArgumentException() }
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
