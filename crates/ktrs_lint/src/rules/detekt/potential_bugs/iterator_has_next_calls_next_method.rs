//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/IteratorHasNextCallsNextMethod.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{find_function_by_name, nodes_in, report_at_name, super_names, CLASS_OR_OBJECT};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IteratorHasNextCallsNextMethod",
            rule_set: "potential-bugs",
            description: "The `hasNext()` method of an Iterator implementation should not call the `next()` method. \
                The state of the iterator should not be changed inside the `hasNext()` method. \
                The `hasNext()` method is not supposed to have any side effects.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(IteratorHasNextCallsNextMethod { meta: meta.clone() }),
    }
}

struct IteratorHasNextCallsNextMethod {
    meta: RuleMeta,
}

impl Rule for IteratorHasNextCallsNextMethod {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &kind in CLASS_OR_OBJECT {
            for &class in ctx.nodes(kind) {
                if !super_names(t, class).any(|n| n == "Iterator") {
                    continue;
                }
                let Some(has_next) = find_function_by_name(t, class, "hasNext") else { continue };
                let calls_next = nodes_in(ctx, CALL_EXPRESSION, has_next)
                    .iter()
                    .any(|c| t.callee_expression(*c).is_some_and(|callee| t.node_text(callee) == "next"));
                if calls_next {
                    report_at_name(
                        ctx,
                        class,
                        "Calling hasNext() on an Iterator should have no side-effects. Calling next() is a side effect.",
                    );
                }
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/IteratorHasNextCallsNextMethodSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn reports_wrong_iterator_implementation() {
        let code = trim_indent(
            r#"
            // reports IteratorNotThrowingNoSuchElementException, IteratorHasNextCallsNextMethod
            class IteratorImpl2 : Iterator<String> {
                override fun hasNext(): Boolean {
                    next()
                    return true
                }

                override fun next(): String {
                    return ""
                }
            }

            class IteratorImplContainer {
                // reports IteratorNotThrowingNoSuchElementException, IteratorHasNextCallsNextMethod
                object IteratorImplNegative3 : Iterator<String> {
                    override fun hasNext(): Boolean {
                        next()
                        return true
                    }

                    override fun next(): String {
                        throw IllegalStateException()
                    }
                }
            }

            // reports IteratorNotThrowingNoSuchElementException, IteratorHasNextCallsNextMethod
            interface InterfaceIterator : Iterator<String> {
                override fun hasNext(): Boolean {
                    next()
                    return true
                }

                override fun next(): String {
                    return ""
                }
            }

            // reports IteratorNotThrowingNoSuchElementException, IteratorHasNextCallsNextMethod
            abstract class AbstractIterator : Iterator<String> {
                override fun hasNext(): Boolean {
                    if (true) {
                        next()
                    }
                    return true
                }

                override fun next(): String {
                    return ""
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 4);
    }

    #[test]
    fn does_not_report_correct_iterator_implementations() {
        let code = trim_indent(
            r#"
            import java.util.NoSuchElementException

            class IteratorImplOk : Iterator<String> {

                override fun hasNext(): Boolean {
                    return true
                }

                override fun next(): String {
                    if (!hasNext()) throw NoSuchElementException()
                    return ""
                }

                // next method overload should not be reported
                private fun next(i: Int) {
                }
            }

            class NoIteratorImpl

            abstract class AbstractIteratorNotOverridden : Iterator<String>
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
