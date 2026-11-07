//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/PrintStackTrace.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{catch_body, catch_parameter, nodes_in};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Do not print a stack trace. These debug statements should be removed or replaced with a logger.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PrintStackTrace",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(PrintStackTrace { meta: meta.clone() }),
    }
}

struct PrintStackTrace {
    meta: RuleMeta,
}

impl Rule for PrintStackTrace {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            // `getCallNameExpression()?.getReceiverExpression()`: for a name that is the callee of
            // a call, the receiver of the qualified expression the call is the selector of.
            let is_dump_stack = t.callee_expression(call).is_some_and(|c| t.kind(c) == REFERENCE_EXPRESSION && t.node_text(c) == "dumpStack");
            let receiver = t
                .parent(call)
                .filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION))
                .and_then(|q| t.receiver_expression(q))
                .filter(|r| *r != call);
            if is_dump_stack && receiver.is_some_and(|r| t.node_text(r) == "Thread") {
                ctx.report(call, DESCRIPTION);
            }
        }
        for &catch in ctx.nodes(CATCH) {
            let Some(body) = catch_body(t, catch) else { continue };
            let param_name = catch_parameter(t, catch).and_then(|p| t.name(p));
            for &reference in nodes_in(ctx, REFERENCE_EXPRESSION, body) {
                // `nextSibling?.nextSibling` (siblings include tokens, e.g. `e` `.` `printStackTrace()`).
                let method_call = t.next_sibling(reference).and_then(|s| t.next_sibling(s));
                let prints_stack_trace = method_call
                    .is_some_and(|m| t.kind(m) == CALL_EXPRESSION && t.node_text(m).starts_with("printStackTrace("));
                if Some(t.node_text(reference)) == param_name && prints_stack_trace {
                    ctx.report(reference, DESCRIPTION);
                }
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/PrintStackTraceSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn prints_a_stacktrace() {
        let code = trim_indent(
            r#"
                fun x() {
                    try {
                    } catch (e: Exception) {
                        e.printStackTrace()
                    }
                }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn prints_a_stacktrace_in_nested_call_expression() {
        let code = trim_indent(
            r#"
                fun x() {
                    run {
                        try {
                            check(false)
                        } catch (e: IllegalStateException) {
                            e.printStackTrace()
                        }
                    }
                }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_print_a_stacktrace() {
        let code = trim_indent(
            r#"
                fun x() {
                    try {
                    } catch (e: Exception) {
                        e.fillInStackTrace()
                        val msg = e.message
                        fun printStackTrace() {}
                        printStackTrace()
                    }
                }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn prints_one() {
        let code = trim_indent(
            r#"
                fun x() {
                    Thread.dumpStack()

                    fun dumpStack() {}
                    dumpStack()
                }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }
}
