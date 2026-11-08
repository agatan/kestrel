//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnusedParameter.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use rustc_hash::FxHashMap;

use crate::config::Config;
use crate::psi::{unquote, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnusedParameter",
            rule_set: "style",
            description: "Function parameter is unused and should be removed.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UnusedParameter { meta: meta.clone(), allowed_names: regex(meta, config, "allowedNames", "ignored|expected") })
        },
    }
}

struct UnusedParameter {
    meta: RuleMeta,
    allowed_names: JavaRegex,
}

/// `KtReferenceExpression` node kinds.
fn is_reference_expression(kind: ktrs_syntax::SyntaxKind) -> bool {
    matches!(
        kind,
        REFERENCE_EXPRESSION
            | OPERATION_REFERENCE
            | LABEL
            | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION
            | CONSTRUCTOR_DELEGATION_REFERENCE
            | CALL_EXPRESSION
            | ARRAY_ACCESS_EXPRESSION
    )
}

/// `isAllowedToHaveUnusedParameters()`.
fn is_allowed_to_have_unused_parameters(t: &SyntaxTree, f: NodeId) -> bool {
    [ABSTRACT_KEYWORD, OPEN_KEYWORD, OVERRIDE_KEYWORD, OPERATOR_KEYWORD, EXTERNAL_KEYWORD, EXPECT_KEYWORD, ACTUAL_KEYWORD, PROTECTED_KEYWORD]
        .into_iter()
        .any(|k| t.has_modifier(f, k))
        || t.is_main_function(f)
}

/// Whether detekt's visitor reaches `f`: it does not descend into expect classes/objects,
/// interfaces, external classes or functions that may have unused parameters.
fn is_visited(t: &SyntaxTree, f: NodeId) -> bool {
    !t.ancestors(f).any(|a| match t.kind(a) {
        CLASS | ENUM_ENTRY => t.has_modifier(a, EXPECT_KEYWORD) || t.is_interface(a) || t.has_modifier(a, EXTERNAL_KEYWORD),
        OBJECT_DECLARATION => t.has_modifier(a, EXPECT_KEYWORD),
        FUN => is_allowed_to_have_unused_parameters(t, a),
        _ => false,
    })
}

/// `nameAsSafeName.identifier`.
fn safe_name(t: &SyntaxTree, p: NodeId) -> &str {
    t.name(p).unwrap_or("<no name provided>")
}

impl Rule for UnusedParameter {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            if is_allowed_to_have_unused_parameters(t, f) || !is_visited(t, f) {
                continue;
            }
            // Later parameters with the same name replace earlier ones, like detekt's map.
            let mut parameters: FxHashMap<&str, NodeId> = FxHashMap::default();
            for p in t.value_parameters(f) {
                let name = safe_name(t, p);
                if !self.allowed_names.matches(name) {
                    parameters.insert(name, p);
                }
            }
            if parameters.is_empty() {
                continue;
            }
            for d in t.descendants(f) {
                let kind = t.kind(d);
                if kind == PROPERTY && t.is_local(d) {
                    parameters.remove(safe_name(t, d));
                } else if is_reference_expression(kind) && t.parent(d).is_some_and(|p| t.kind(p) != VALUE_ARGUMENT_NAME) {
                    // `removeSurrounding("`")`
                    let text = t.node_text(d);
                    parameters.remove(unquote(text));
                }
                if parameters.is_empty() {
                    break;
                }
            }
            let mut unused: Vec<NodeId> = parameters.into_values().collect();
            unused.sort();
            for p in unused {
                let ident = t.name_identifier(p).unwrap_or(p);
                let n = t.node(ident);
                ctx.report_range(p, n.start, n.end, format!("Function parameter `{}` is unused.", safe_name(t, p)));
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnusedParameterSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;
    use crate::rules::detekt::test_util::{lint, messages, starts, trim_indent};

    count_case!(does_not_report_function_parameter_used_by_implicit_invoke, "", r#"
        fun <T, R> apply(f: (R) -> T, value: R): T = f(value)
    "#, 0);
    count_case!(does_not_report_zero_argument_function_parameter_used_by_implicit_invoke, "", r#"
        fun elapsed(now: () -> Long): Long = now() - 1
    "#, 0);
    #[test]
    fn reports_only_function_parameter_not_used_by_implicit_invoke() {
        let code = "fun apply(used: () -> Int, unused: () -> Int): Int = used()";
        assert_eq!(messages(&lint(super::provider(), code)), vec!["Function parameter `unused` is unused."]);
    }

    count_case!(reports_single_parameters_if_they_are_unused_in_public_function, "", "fun function(unusedParameter: Int): Int {\n    return 5\n}", 1);
    count_case!(does_not_report_single_parameters_if_they_used_in_return_statement_in_public_function, "", "fun function(used: Int): Int {\n    return used\n}", 0);
    count_case!(does_not_report_single_parameters_if_they_used_in_public_function, "", "fun function(used: Int) {\n    println(used)\n}", 0);
    count_case!(reports_parameters_that_are_unused_in_return_statement_in_public_function, "", "fun function(unusedParameter: Int, usedParameter: Int): Int {\n    return usedParameter\n}", 1);
    count_case!(reports_parameters_that_are_unused_in_public_function, "", "fun function(unusedParameter: Int, usedParameter: Int) {\n    println(usedParameter)\n}", 1);
    count_case!(reports_single_parameters_if_they_are_unused_in_private_function, "", r#"
        class Test {
            val value = usedMethod(1)

            private fun usedMethod(unusedParameter: Int): Int {
                return 5
            }
        }
    "#, 1);
    count_case!(reports_two_parameters_if_they_are_unused_and_called_the_same_in_different_methods, "", r#"
        class Test {
            val value = usedMethod(1)
            val value2 = usedMethod2(1)

            private fun usedMethod(unusedParameter: Int): Int {
                return 5
            }

            private fun usedMethod2(unusedParameter: Int): Int {
                return 5
            }
        }
    "#, 2);
    count_case!(does_not_report_single_parameters_if_they_used_in_return_statement_in_private_function, "", r#"
        class Test {
            val value = usedMethod(1)

            private fun usedMethod(used: Int): Int {
                return used
            }
        }
    "#, 0);
    count_case!(does_not_report_single_parameters_if_they_used_in_private_function, "", r#"
        class Test {
            val value = usedMethod(1)

            private fun usedMethod(used: Int) {
                println(used)
            }
        }
    "#, 0);
    count_case!(reports_parameters_that_are_unused_in_return_statement_in_private_function, "", r#"
        class Test {
            val value = usedMethod(1, 2)

            private fun usedMethod(unusedParameter: Int, usedParameter: Int): Int {
                return usedParameter
            }
        }
    "#, 1);
    count_case!(reports_parameters_that_are_unused_in_private_function, "", r#"
        class Test {
            val value = usedMethod(1, 2)

            private fun usedMethod(unusedParameter: Int, usedParameter: Int) {
                println(usedParameter)
            }
        }
    "#, 1);
    count_case!(does_not_report_single_parameters_if_they_used_in_guard_clause, "", r#"
        fun function(used: Boolean) {
            val a = '1'.digitToInt() + 1
            val c = false
            when (a) {
                1 if used -> Unit
                2 -> if (c) Unit else Unit
            }
        }
    "#, 0);
    count_case!(suppress_does_not_report_annotated_parameters, "", r#"fun foo(@Suppress("UnusedParameter") unused: String){}"#, 0);
    #[test]
    fn suppress_reports_parameters_without_annotation() {
        let code = r#"fun foo(@Suppress("UnusedParameter") unused: String, unusedWithoutAnnotation: String){}"#;
        assert_eq!(messages(&lint(super::provider(), code)), vec!["Function parameter `unusedWithoutAnnotation` is unused."]);
    }
    count_case!(suppress_does_not_report_parameters_in_annotated_function, "", "@Suppress(\"UnusedParameter\")\nfun foo(unused: String, otherUnused: String){}", 0);
    count_case!(suppress_does_not_report_parameters_in_annotated_class, "", r#"
        @Suppress("UnusedParameter")
        class Test {
            fun foo(unused: String, otherUnused: String){}
            fun bar(unused: String){}
        }
    "#, 0);
    count_case!(suppress_does_not_report_parameters_in_annotated_object, "", "@Suppress(\"UnusedParameter\")\nobject Test {\n    fun foo(unused: String){}\n}", 0);
    count_case!(suppress_does_not_report_parameters_in_class_with_annotated_outer_class, "", r#"
        @Suppress("UnusedParameter")
        class Test {
            fun foo(unused: String){}

            class InnerTest {
                fun bar(unused: String){}
            }
        }
    "#, 0);
    #[test]
    fn error_messages_are_specific_for_function_parameters() {
        assert_eq!(messages(&lint(super::provider(), "fun foo(unused: Int){}")), vec!["Function parameter `unused` is unused."]);
    }
    count_case!(main_does_not_report_the_args_parameter_of_the_main_function_inside_an_object, "", r#"
        object O {

            @JvmStatic
            fun main(args: Array<String>) {
                println("b")
            }
        }
    "#, 0);
    count_case!(main_does_not_report_the_args_parameter_of_the_main_function_as_top_level_function, "", "fun main(args: Array<String>) {\n    println(\"b\")\n}", 0);
    count_case!(backtick_does_not_report_used_backtick_parameters, "", "fun test(`foo bar`: Int) = `foo bar`", 0);
    #[test]
    fn highlights_declaration_name_parameter() {
        let code = trim_indent(
            r#"
            class Test {
                fun test(
                    /**
                     * kdoc
                     */
                    x: Int
                ) = 1
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), vec![(6, 9)]);
    }
    #[test]
    fn named_argument_unused_parameter() {
        let code = "fun foo(modifier: Int) {\n    bar(modifier = 1)\n}\n\nfun bar(modifier: Int) {\n    println(modifier)\n}";
        assert_eq!(starts(&lint(super::provider(), code)), vec![(1, 9)]);
    }
    count_case!(named_argument_used_parameter, "", "fun foo(modifier: Int) {\n    bar(modifier = modifier)\n}\n\nfun bar(modifier: Int) {\n    println(modifier)\n}", 0);
    count_case!(actual_should_not_report_unused_parameters_in_actual_functions, "", r#"
        actual class Foo {
            actual fun bar(i: Int) {}
            actual fun baz(i: Int, s: String) {}
        }
    "#, 0);
    count_case!(actual_should_not_report_unused_parameters_in_actual_constructors, "", "actual class Foo actual constructor(bar: String) {}", 0);
}
