//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/IteratorNotThrowingNoSuchElementException.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{find_function_by_name, nodes_in, report_at_name, super_names, CLASS_OR_OBJECT};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IteratorNotThrowingNoSuchElementException",
            rule_set: "potential-bugs",
            description: "The `next()` method of an `Iterator` implementation should throw a `NoSuchElementException` \
                when there are no more elements to return.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(IteratorNotThrowingNoSuchElementException { meta: meta.clone() }),
    }
}

struct IteratorNotThrowingNoSuchElementException {
    meta: RuleMeta,
}

impl Rule for IteratorNotThrowingNoSuchElementException {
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
                let Some(next) = find_function_by_name(t, class, "next") else { continue };
                let throws_no_such_element = nodes_in(ctx, THROW, next).iter().any(|&throw| {
                    t.first_expression_child(throw)
                        .filter(|e| t.kind(*e) == CALL_EXPRESSION)
                        .and_then(|call| t.callee_expression(call))
                        .is_some_and(|callee| t.node_text(callee) == "NoSuchElementException")
                });
                if !throws_no_such_element {
                    report_at_name(
                        ctx,
                        class,
                        "This implementation of Iterator does not correctly implement the next() method as \
                        it doesn't throw a NoSuchElementException when no elements remain in the Iterator.",
                    );
                }
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/IteratorNotThrowingNoSuchElementExceptionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    #[test]
    fn reports_invalid_next_implementations() {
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
        let findings = lint(super::provider(), &code);
        assert_eq!(findings.len(), 4);
        assert_eq!(
            messages(&findings)[0],
            "This implementation of Iterator does not correctly implement the next() method as it doesn't throw a \
            NoSuchElementException when no elements remain in the Iterator."
        );
    }

    #[test]
    fn does_not_report_correct_next_implementations() {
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
