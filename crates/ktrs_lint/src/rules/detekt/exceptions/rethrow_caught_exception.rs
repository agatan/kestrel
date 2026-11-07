//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/RethrowCaughtException.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util::{catch_body, catch_parameter, thrown_expression};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Do not rethrow a caught exception of the same type.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "RethrowCaughtException",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(RethrowCaughtException { meta: meta.clone() }),
    }
}

struct RethrowCaughtException {
    meta: RuleMeta,
}

/// The throw expression of a catch clause whose body starts with `throw <parameter name>`.
fn violating_throw_expression(t: &SyntaxTree, catch: NodeId) -> Option<NodeId> {
    let exception_name = catch_parameter(t, catch).and_then(|p| t.name(p));
    // `catchBody?.children?.firstOrNull()`: PSI `getChildren()` skips tokens and comments.
    let first_statement = catch_body(t, catch).and_then(|b| t.children(b).find(|c| !t.kind(*c).is_token()));
    let throw = first_statement.filter(|s| t.kind(*s) == THROW)?;
    (thrown_expression(t, throw).map(|e| t.node_text(e)) == exception_name).then_some(throw)
}

impl Rule for RethrowCaughtException {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let mut violations = Vec::new();
        for &try_ in ctx.nodes(TRY) {
            violations.clear();
            violations.extend(t.children_of_kind(try_, CATCH).map(|c| violating_throw_expression(t, c)));
            // `takeLastWhile { it != null }`: only the trailing run of violating catch clauses.
            for throw in violations.iter().rev().map_while(|v| *v) {
                ctx.report(throw, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/RethrowCaughtExceptionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, starts, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_when_the_same_exception_is_rethrown() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw e
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_not_report_when_the_other_exception_is_rethrown_with_same_name() {
        let code = r#"
            class A {
                private lateinit var e: Exception
                fun f() {
                    try {
                    } catch (e: IllegalStateException) {
                        throw this.e
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn reports_when_the_same_exception_succeeded_by_dead_code_is_rethrown() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw e
                    print("log")
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_when_the_same_nested_exception_is_rethrown() {
        let code = r#"
            fun f() {
                try {
                } catch (outer: IllegalStateException) {
                    try {
                    } catch (inner: IllegalStateException) {
                        throw inner
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_not_report_a_wrapped_exception() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalArgumentException(e)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_wrapped_exceptions() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw IllegalArgumentException(e)
                } catch (f: Exception) {
                    throw IllegalArgumentException("msg", f)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_logged_exceptions() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    print(e)
                } catch (f: Exception) {
                    print(f)
                    throw IllegalArgumentException("msg", f)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_when_taking_specific_actions_before_throwing_the_exception() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    print("log") // taking specific action before throwing the exception
                    throw e
                }
                try {
                } catch (e: IllegalStateException) {
                    print(e.message) // taking specific action before throwing the exception
                    throw e
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_when_exception_rethrown_only_in_first_catch() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw e
                } catch (e: Exception) {
                    print(e)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_when_some_work_is_done_in_last_catch() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw e
                } catch (e: Exception) {
                    print(e)
                    throw e
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_when_there_is_no_catch_clauses() {
        let code = r#"
            fun f() {
                try {
                } finally {
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn reports_when_exception_rethrown_in_last_catch() {
        let code = r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    print(e)
                } catch (e: Exception) {
                    throw e
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_2_violations_for_each_catch() {
        let code = trim_indent(
            r#"
            fun f() {
                try {
                } catch (e: IllegalStateException) {
                    throw e
                } catch (e: Exception) {
                    // some comment
                    throw e
                }
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), [(4, 9), (7, 9)]);
    }
}
