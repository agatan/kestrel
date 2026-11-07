//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/EqualsAlwaysReturnsTrueOrFalse.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::util::{nodes_in, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EqualsAlwaysReturnsTrueOrFalse",
            rule_set: "potential-bugs",
            description: "Having an `equals()` method that always returns true or false is not a good idea. \
                It does not follow the contract of this method. \
                Consider a good default implementation (e.g. `this == other`).",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(EqualsAlwaysReturnsTrueOrFalse { meta: meta.clone() }),
    }
}

struct EqualsAlwaysReturnsTrueOrFalse {
    meta: RuleMeta,
}

fn returns_boolean_constant(ctx: &FileContext<'_>, function: NodeId) -> bool {
    let t = ctx.tree;
    let Some(body) = t.body_expression(function) else { return false };
    if matches!(t.kind(body), NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | INTEGER_CONSTANT) {
        return t.kind(body) == BOOLEAN_CONSTANT;
    }
    // `isSingleReturnWithBooleanConstant`
    let all_returns = nodes_in(ctx, RETURN, body);
    let is_in_block = |r: NodeId| {
        t.parent(r).is_some_and(|p| p == body || (t.kind(p) == ANNOTATED_EXPRESSION && t.parent(p) == Some(body)))
    };
    let returns_in_block = all_returns.iter().filter(|r| is_in_block(**r)).count();
    let Some(last_valid) = all_returns.iter().copied().find(|r| is_in_block(*r)).and_then(|r| t.returned_expression(r)) else {
        return false;
    };
    let has_no_nested_return_expression = all_returns.len() == returns_in_block;
    t.kind(last_valid) == BOOLEAN_CONSTANT
        && (has_no_nested_return_expression
            || all_returns.iter().all(|r| t.returned_expression(*r).is_some_and(|e| t.node_text(e) == t.node_text(last_valid))))
}

impl Rule for EqualsAlwaysReturnsTrueOrFalse {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            if t.is_equals_function(f) && returns_boolean_constant(ctx, f) {
                report_at_name(ctx, f, "This equals function always returns the same result regardless of the input parameters.");
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/EqualsAlwaysReturnsTrueOrFalseSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_equals_methods() {
        let code = r#"
            // reports 1 for every equals method
            class EqualsReturnsTrue {

                override fun equals(other: Any?): Boolean {
                    return true
                }
            }

            class EqualsReturnsFalse {

                override fun equals(other: Any?): Boolean {
                    return false
                }
            }

            class EqualsReturnsFalseWithUnreachableReturnStatement {

                override fun equals(other: Any?): Boolean {
                    return false
                    return true
                }
            }

            class EqualsReturnsFalseWithUnreachableCode {

                override fun equals(other: Any?): Boolean {
                    return false
                    val i = 0
                }
            }

            class EqualsReturnsConstantExpression {

                override fun equals(other: Any?) = false
            }

            class EqualsWithTwoReturnExpressions {

                override fun equals(other: Any?): Boolean {
                    if (other is Int) {
                        return true
                    }
                    return true
                }
            }
        "#;
        assert_eq!(findings(code), 6);
    }

    #[test]
    fn does_not_report_equals_methods() {
        let code = r#"
            class EqualsReturnsTrueOrFalse {

                override fun equals(other: Any?): Boolean {
                    if (other is Int) {
                        return true
                    }
                    return false
                }
            }

            class CorrectEquals {

                override fun equals(other: Any?): Boolean {
                    return this.toString() == other.toString()
                }
            }

            class ReferentialEquality {

                override fun equals(other: Any?): Boolean {
                    return this === other
                }
            }

            fun equals(other: Any?): Boolean {
                return false
            }

            class NotOverridingEquals {

                fun equal(other: Any?): Boolean {
                    return true
                }
            }

            class WrongEqualsParameterList {

                fun equals(other: Any, i: Int): Boolean {
                    return true
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn detects_and_doesnt_crash_when_return_expression_is_annotated_2021() {
        let code = r#"
            class C {
                override fun equals(other: Any?): Boolean {
                    @Suppress("UnsafeCallOnNullableType")
                    return true
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn detects_and_doesnt_crash_when_the_equals_method_contains_no_return_expression_2103() {
        let code = r#"
            open class SuperClass

            data class Item(val text: String) : SuperClass() {
                override fun equals(other: Any?): Boolean = (other as? Item)?.text == this.text
                override fun hashCode(): Int = text.hashCode()
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn doesnt_report_when_custom_method_named_equals_with_extension_receiver_is_used_6569() {
        let code = r#"
            open class Base1 {
                open fun Base1.equals(other: Any?): Boolean {
                    return false
                }
            }
            class A1 : Base1() {
                override fun Base1.equals(other: Any?): Boolean {
                    return true
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }
}
