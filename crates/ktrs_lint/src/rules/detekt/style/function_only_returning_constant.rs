//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/FunctionOnlyReturningConstant.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part1::{name_range, path_glob_regexes};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionOnlyReturningConstant",
            rule_set: "style",
            description: "A function that only returns a constant is misleading. Consider declaring a constant instead.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(FunctionOnlyReturningConstant {
                meta: meta.clone(),
                ignore_overridable_function: config.bool_or("ignoreOverridableFunction", true),
                ignore_actual_function: config.bool_or("ignoreActualFunction", true),
                excluded_functions: path_glob_regexes(meta, config, "excludedFunctions", &[]),
            })
        },
    }
}

struct FunctionOnlyReturningConstant {
    meta: RuleMeta,
    ignore_overridable_function: bool,
    ignore_actual_function: bool,
    excluded_functions: Vec<JavaRegex>,
}

impl Rule for FunctionOnlyReturningConstant {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            if self.is_not_ignored(t, function) && !self.is_excluded(t, function) && is_returning_a_constant(t, function) {
                let name = t.name(function).unwrap_or("<no name provided>");
                let (start, end) = name_range(t, function);
                ctx.report_range(function, start, end, format!("{name} is returning a constant. Prefer declaring a constant instead."));
            }
        }
    }
}

impl FunctionOnlyReturningConstant {
    fn is_not_ignored(&self, t: &SyntaxTree, function: NodeId) -> bool {
        let overridable = t.is_override(function) || t.is_open(function) || is_in_interface(t, function);
        !(self.ignore_overridable_function && overridable) && !(self.ignore_actual_function && t.has_modifier(function, ACTUAL_KEYWORD))
    }

    fn is_excluded(&self, t: &SyntaxTree, function: NodeId) -> bool {
        t.name(function).is_some_and(|n| self.excluded_functions.iter().any(|r| r.matches(n)))
    }
}

/// `containingClass()` (closest enclosing `KtClass`, not objects) is an interface.
fn is_in_interface(t: &SyntaxTree, function: NodeId) -> bool {
    t.ancestor_of_kind(function, CLASS).is_some_and(|c| t.is_interface(c))
}

fn is_returning_a_constant(t: &SyntaxTree, function: NodeId) -> bool {
    let Some(body) = t.body_expression(function) else { return false };
    if is_constant_expression(t, body) {
        return true;
    }
    // `bodyExpression?.children?.singleOrNull() as? KtReturnExpression` (composite children)
    let mut children = t.children(body).filter(|c| !t.kind(*c).is_token());
    match (children.next(), children.next()) {
        (Some(ret), None) if t.kind(ret) == RETURN => t.returned_expression(ret).is_some_and(|e| is_constant_expression(t, e)),
        _ => false,
    }
}

fn is_constant_expression(t: &SyntaxTree, e: NodeId) -> bool {
    match t.kind(e) {
        NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | INTEGER_CONSTANT => true,
        STRING_TEMPLATE => !t.has_interpolation(e),
        _ => false,
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/FunctionOnlyReturningConstantSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    fn code() -> String {
        trim_indent(
            r#"
            fun functionReturningConstantString() = "1" // reports 1

            fun functionReturningConstantString(str: String) = "str: $$" // reports 1

            fun functionReturningConstantEscapedString(str: String) = "str: \$str" // reports 1

            fun functionReturningConstantChar() = '1' // reports 1

            fun functionReturningConstantInt(): Int { // reports 1
                return 1
            }

            @Suppress("EqualsOrHashCode", "RedundantSuppression")
            open class FunctionReturningConstant {

                open fun f() = 1 // reports 1
                override fun hashCode() = 1 // reports 1
            }

            interface InterfaceFunctionReturningConstant {

                fun interfaceFunctionWithImplementation() = 1 // reports 1

                class NestedClassFunctionReturningConstant {

                    fun interfaceFunctionWithImplementation() = 1 // reports 1
                }
            }
            "#,
        )
    }

    fn actual_function_code() -> String {
        trim_indent(
            r#"
            actual class ActualFunctionReturningConstant {
                actual fun f() = 1
            }
            "#,
        )
    }

    #[test]
    fn reports_functions_which_return_constants() {
        let findings = lint(super::provider(), &code());
        assert_eq!(findings.len(), 6);
        assert_eq!(messages(&findings)[0], "functionReturningConstantString is returning a constant. Prefer declaring a constant instead.");
    }

    #[test]
    fn reports_overridden_functions_which_return_constants() {
        assert_eq!(lint_with(super::provider(), "ignoreOverridableFunction: false", &code()).len(), 9);
    }

    #[test]
    fn does_not_report_actual_functions_which_return_constants() {
        assert!(lint(super::provider(), &actual_function_code()).is_empty());
    }

    #[test]
    fn reports_actual_functions_which_return_constants() {
        assert_eq!(lint_with(super::provider(), "ignoreActualFunction: false", &actual_function_code()).len(), 1);
    }

    #[test]
    fn does_not_report_excluded_function_which_returns_a_constant() {
        assert!(lint_with(super::provider(), "excludedFunctions: ['f']", "fun f() = 1").is_empty());
    }

    #[test]
    fn does_not_report_wildcard_excluded_function_which_returns_a_constant() {
        assert!(lint_with(super::provider(), "excludedFunctions: ['f*ion']", "fun function() = 1").is_empty());
    }

    #[test]
    fn does_not_report_functions_which_do_not_return_constants() {
        let code = trim_indent(
            r#"
            fun functionNotReturningConstant1() = 1 + 1

            fun functionNotReturningConstant2(): Int {
                return 1 + 1
            }

            fun functionNotReturningConstantString1(str: String) = "str: $str"
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
