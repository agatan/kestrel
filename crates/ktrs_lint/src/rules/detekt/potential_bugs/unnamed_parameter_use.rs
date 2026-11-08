//! Port of detekt UnnamedParameterUse.kt (detekt contributors, Apache-2.0).
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::typed_util::FunctionMatcher;
use ktrs_semantic::SymbolOrigin;
use ktrs_syntax::kind::SyntaxKind::*;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnamedParameterUse",
            rule_set: "potential-bugs",
            description: "Passing no named parameters can cause issue when parameters order change",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| {
            Box::new(UnnamedParameterUse {
                meta: meta.clone(),
                config: config.clone(),
            })
        },
    }
}
struct UnnamedParameterUse {
    meta: RuleMeta,
    config: Config,
}
#[derive(PartialEq, Eq)]
struct ParamInfo {
    name: Option<String>,
    named: bool,
    vararg: bool,
    same_name: bool,
}
impl Rule for UnnamedParameterUse {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let single = self.config.bool_or("allowSingleParamUse", true);
        let adjacent = self
            .config
            .bool_or("allowAdjacentDifferentTypeParams", true);
        let same = self.config.bool_or("ignoreArgumentsMatchingNames", true);
        let ignored: Vec<_> = crate::rules::detekt::common::values_with_reason(
            &self.meta,
            &self.config,
            "ignoreFunctionCall",
            &[],
        )
        .into_iter()
        .map(|v| {
            FunctionMatcher::from_signature(&v.value).unwrap_or_else(|| {
                crate::rules::detekt::common::invalid_config(
                    &self.meta,
                    "ignoreFunctionCall",
                    format!("invalid function signature: {}", v.value),
                )
            })
        })
        .collect();
        for &node in ctx.nodes(CALL_EXPRESSION) {
            let Some(list) = t.first_child_of_kind(node, VALUE_ARGUMENT_LIST) else {
                continue;
            };
            let args: Vec<_> = t
                .children(list)
                .filter(|n| t.kind(*n) == VALUE_ARGUMENT)
                .collect();
            if args.is_empty() {
                continue;
            }
            let Some(call) = sem.call(node) else { continue };
            let symbol = call.symbol();
            let info = symbol.info();
            if !info.has_stable_parameter_names
                || matches!(
                    info.origin,
                    SymbolOrigin::JavaSource | SymbolOrigin::JavaLibrary
                )
                || ignored.iter().any(|m| m.matches(sem, symbol))
            {
                continue;
            }
            let params = symbol.value_parameters();
            let mapped: Vec<_> = args
                .iter()
                .map(|arg| {
                    let expression = t.argument_expression(*arg);
                    let param = expression
                        .and_then(|e| call.arguments().iter().find(|m| m.node == e))
                        .and_then(|m| params.get(m.parameter as usize));
                    ParamInfo {
                        name: param.map(|p| p.name.clone()),
                        named: t.first_child_of_kind(*arg, VALUE_ARGUMENT_NAME).is_some(),
                        vararg: param.is_some_and(|p| p.vararg_element.is_some()),
                        same_name: param
                            .zip(expression)
                            .is_some_and(|(p, e)| p.name == t.node_text(e)),
                    }
                })
                .collect();
            if single && mapped.iter().all(|p| *p == mapped[0]) {
                continue;
            }
            if adjacent
                && (0..args.len().saturating_sub(1)).all(|i| {
                    let a = &mapped[i];
                    let b = &mapped[i + 1];
                    (same && (a.same_name || b.same_name))
                        || t.node_text(args[i]) == t.node_text(args[i + 1])
                        || a.named
                        || b.named
                        || a.vararg
                        || b.vararg
                        || {
                            let types = t
                                .argument_expression(args[i])
                                .and_then(|e| sem.expression_type(e))
                                .zip(
                                    t.argument_expression(args[i + 1])
                                        .and_then(|e| sem.expression_type(e)),
                                );
                            types.is_some_and(|(a, b)| {
                                !a.is_subtype_of_type(b) && !b.is_subtype_of_type(a)
                            })
                        }
                })
            {
                continue;
            }
            if mapped.iter().any(|p| !p.named && !(same && p.same_name)) {
                let target = t.callee_expression(node).unwrap_or(node);
                ctx.report(target, format!("Consider using named parameters in {} as they make usage of the function more safe.", t.node_text(target)));
            }
        }
    }
}

// Every upstream UnnamedParameterUseSpec.kt case (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        does_not_report_for_no_param_function_call,
        "",
        r###"
            fun f() {
                println("f called")
            }

            fun test() {
                f()
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_single_unnamed_param_by_default,
        "",
        r###"
            fun f(enabled: Boolean) {
                println(enabled)
            }

            fun test() {
                f(true)
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_single_unnamed_param_when_ignoresingleparamuse_is_true,
        "allowSingleParamUse: true",
        r###"
            fun f(enabled: Boolean) {
                println(enabled)
            }

            fun test() {
                f(true)
            }
        "###,
        0
    );
    typed_case!(does_not_report_single_unnamed_param_when_ignoresingleparamuse_is_true_and_ignoreargumentsmatchingnames_is_false, "allowSingleParamUse: true\nignoreArgumentsMatchingNames: false", r###"
            fun f(enabled: Boolean) {
                println(enabled)
            }

            fun test(active: Boolean) {
                f(active)
            }
        "###, 0);
    typed_case!(report_unnamed_param_when_ignoresingleparamuse_is_true_and_allowadjacentdifferenttypeparams_is_false, "allowSingleParamUse: true\nallowAdjacentDifferentTypeParams: false", r###"
            fun f(enabled: Boolean) {
                println(enabled)
            }

            fun test() {
                f(true)
            }
        "###, 0);
    typed_case!(
        does_report_two_unnamed_param_by_default,
        "",
        r###"
            fun f(enabled: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(enabled)
            }

            fun test() {
                f(false, true)
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_two_same_named_params_use_by_default,
        "",
        r###"
            fun f(enabled: Boolean, active: Boolean) {
                if (enabled) println(active)
            }

            fun test(enabled: Boolean, active: Boolean) {
                f(enabled, active)
            }
        "###,
        0
    );
    typed_case!(does_not_report_two_same_named_params_use_by_default_when_allowadjacentdifferenttypeparams_is_false, "allowAdjacentDifferentTypeParams: false", r###"
            fun f(enabled: Boolean, active: Boolean) {
                if (enabled) println(active)
            }

            fun test(enabled: Boolean, active: Boolean) {
                f(enabled, active)
            }
        "###, 0);
    typed_case!(
        does_report_two_same_named_params_use_in_wrong_order_by_default,
        "",
        r###"
            fun f(enabled: Boolean, active: Boolean) {
                if (enabled) println(active)
            }

            fun test(enabled: Boolean, active: Boolean) {
                f(active, enabled)
            }
        "###,
        1
    );
    typed_case!(does_report_two_same_named_params_use_in_wrong_order_by_default_when_allowadjacentdifferenttypeparams_is_false, "allowAdjacentDifferentTypeParams: false", r###"
            fun f(enabled: Boolean, active: Boolean) {
                if (enabled) println(active)
            }

            fun test(enabled: Boolean, active: Boolean) {
                f(active, enabled)
            }
        "###, 1);
    typed_case!(does_not_report_one_same_named_param_with_one_different_named_param_when_allowadjacentdifferenttypeparams_is_true, "allowAdjacentDifferentTypeParams: true", r###"
            fun f(enabled: Boolean, active: Boolean) {
                if (enabled) println(active)
            }

            fun test(allowed: Boolean, active: Boolean) {
                f(allowed, active)
            }
        "###, 0);
    typed_case!(does_report_one_same_named_param_with_one_different_named_param_when_allowadjacentdifferenttypeparams_is_false, "allowAdjacentDifferentTypeParams: false", r###"
            fun f(enabled: Boolean, active: Boolean) {
                if (enabled) println(active)
            }

            fun test(allowed: Boolean, active: Boolean) {
                f(allowed, active)
            }
        "###, 1);
    #[test]
    fn report_uses_the_function_name_as_location_and_message() {
        let code = crate::rules::detekt::test_util::trim_indent(
            r###"
            fun f(enabled: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(enabled)
            }

            fun test() {
                f(false, true)
            }
        "###,
        );
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", &code)
            .expect("stdlib");
        assert_eq!(issues.len(), 1);
        assert_eq!((issues[0].finding.start, issues[0].finding.end), (102, 103));
        assert_eq!(
            issues[0].finding.message,
            "Consider using named parameters in f as they make usage of the function more safe."
        );
    }

    typed_case!(
        does_not_report_two_unnamed_param_when_both_are_same,
        "",
        r###"
            fun f(enabled: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(enabled)
            }

            fun test() {
                f(true, true)
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_two_non_adjacent_unnamed_param_by_default,
        "",
        r###"
            fun f(enabled: Boolean, tag: String, shouldLog: Boolean) {
                if (shouldLog) println(tag + enabled.toString())
            }

            fun test() {
                f(true, "", false)
            }
        "###,
        0
    );
    typed_case!(does_not_report_two_same_type_separated_by_correctly_named_same_type_with_allowadjacentdifferenttypeparams_true, "", r###"
            fun f(enabled: Boolean, isFatal: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(isFatal.toString() + enabled.toString())
            }

            fun test(isFatal: Boolean) {
                f(true, isFatal, false)
            }
        "###, 0);
    typed_case!(does_not_report_two_same_type_separated_by_correctly_named_same_type_with_allowadjacentdifferenttypeparams_false, "allowAdjacentDifferentTypeParams: false", r###"
            fun f(enabled: Boolean, isFatal: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(isFatal.toString() + enabled.toString())
            }

            fun test(isFatal: Boolean) {
                f(true, isFatal, false)
            }
        "###, 1);
    typed_case!(does_not_report_two_same_type_separated_by_correctly_named_different_type_with_allowadjacentdifferenttypeparams_true, "", r###"
            fun f(enabled: Boolean, level: Int, shouldLog: Boolean) {
                if (shouldLog) println(level.toString() + enabled.toString())
            }

            fun test(level: Int) {
                f(true, level, false)
            }
        "###, 0);
    typed_case!(
        does_report_two_non_adjacent_unnamed_param_when_allowadjacentdifferenttypeparams_is_false,
        "",
        r###"
            fun f(enabled: Boolean, tag: String, shouldLog: Boolean) {
                if (shouldLog) println(tag + enabled.toString())
            }

            fun test() {
                f(true, "", true)
            }
        "###,
        0
    );
    typed_case!(
        does_report_two_adjacent_param_with_different_type_with_one_being_supertype,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            fun f(enabled: Boolean, tag1: String, tag2: CharSequence) {
                /* no-op */
            }


            fun test() {
                f(enabled = true, "tag1", "tag2")
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_two_adjacent_same_type_param_with_one_named_param_with_adjacent_allowed,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            fun f(tag: String, enabled: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(tag + enabled.toString())
            }

            fun test() {
                f("", enabled = true, true)
            }
        "###,
        0
    );
    typed_case!(does_not_report_two_adjacent_same_type_param_with_one_named_last_param_with_adjacent_allowed, "allowAdjacentDifferentTypeParams: true", r###"
            fun f(tag: String, enabled: Boolean, shouldLog: Boolean) {
                if (shouldLog) println(tag + enabled.toString())
            }

            fun test() {
                f("", enabled = true, true)
            }
        "###, 0);
    typed_case!(
        does_not_report_non_kotlin_function,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            fun test() {
                System.out.write(byteArrayOf(), 9, 9)
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_single_trailing_lambda_param,
        "allowSingleParamUse: false\nallowAdjacentDifferentTypeParams: false",
        r###"
            fun useLambda(lambda: () -> Unit) {
                /* no-op */
            }

            fun test() {
                useLambda { 
                    /* no-op */
                }
            }
        "###,
        0
    );
    typed_case!(
        does_report_single_lambda_is_used_inside_braces,
        "allowSingleParamUse: false\nallowAdjacentDifferentTypeParams: false",
        r###"
            fun useLambda(lambda: () -> Unit) {
                /* no-op */
            }

            fun test() {
                useLambda({ 
                    /* no-op */
                })
            }
        "###,
        1
    );
    typed_case!(
        does_report_when_two_lambda_is_used_inside_braces,
        "",
        r###"
            fun useLambda(preCondition: () -> Boolean, lambda: () -> Boolean) {
                /* no-op */
            }

            fun test() {
                useLambda(
                    { true },
                    { false }
                )
            }
        "###,
        1
    );
    typed_case!(
        does_report_when_two_lambda_is_used_inside_braces_with_adjacent_allowed,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            fun useLambda(preCondition: () -> Boolean, lambda: () -> Boolean) {
                /* no-op */
            }

            fun test() {
                useLambda(
                    { true },
                    { false }
                )
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_for_lambda_invocation_8601,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            class OnboardingPhoneNumberNavigator(
                private val onNavigateToRequestPin: (String, String) -> Unit,
            ) {
                fun navigateToRequestPin(
                    country: String,
                    phoneNumber: String,
                ) {
                    onNavigateToRequestPin(country, phoneNumber)
                }
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_for_lambda_invocation_with_named_param,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            class OnboardingPhoneNumberNavigator(
                private val onNavigateToRequestPin: (country: String, phoneNumber: String) -> Unit,
            ) {
                fun navigateToRequestPin(
                    country: String,
                    phoneNumber: String,
                ) {
                    onNavigateToRequestPin(country, phoneNumber)
                }
            }
        "###,
        0
    );
    typed_case!(
        does_report_class_constructor_is_called_without_name,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            class A(x: Int, y: Int)

            fun test() {
                A(1, 2)
            }
        "###,
        1
    );
    typed_case!(
        does_report_class_constructor_is_called_in_delegation,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            interface Behaviour

            class B(i: Int) : Behaviour

            class A(i: Int, j: Int): Behaviour by B(i)

            fun test() {
                A(1, 2)
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_for_a_java_method_call,
        "allowAdjacentDifferentTypeParams: true",
        r###"
            import java.time.LocalDate
            fun main() {
                LocalDate.of(2025, 1, 2)
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_vararg_call_without_name,
        "",
        r###"
                fun a(a: Int, vararg b: Int) {
                    /* no-op */
                }

                fun test() {
                    a(9, 0)
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_vararg_call_with_first_param_with_name,
        "",
        r###"
                fun a(a: Int, vararg b: Int) {
                    /* no-op */
                }

                fun test() {
                    a(a = 9, 0)
                }
            "###,
        0
    );
    typed_case!(
        does_report_vararg_call_with_first_param_with_name_with_ignoresingleparamuse_false,
        "allowSingleParamUse: false\nallowAdjacentDifferentTypeParams: false",
        r###"
                fun a(a: Int, vararg b: Int) {
                    /* no-op */
                }

                fun test() {
                    a(9, 0)
                }
            "###,
        1
    );
    typed_case!(
        does_not_report_one_param_and_one_vararg_param_with_multiple_values,
        "",
        r###"
                fun a(a: Int, vararg b: Int) {
                    /* no-op */
                }

                fun test() {
                    a(9, 0, 0, 0)
                }
            "###,
        0
    );
    typed_case!(
        does_report_one_param_and_one_vararg_param_with_multiple_values,
        "allowSingleParamUse: false\nallowAdjacentDifferentTypeParams: false",
        r###"
                fun a(a: Int, vararg b: Int) {
                    /* no-op */
                }

                fun test() {
                    a(9, 0, 0, 0)
                }
            "###,
        1
    );
    typed_case!(
        does_not_report_vararg_call_with_multiple_values_corresponding_to_same_vararg,
        "",
        r###"
                fun a(vararg a: String) {
                    /* no-op */
                }

                fun test() {
                    a("", "", "")
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_vararg_param_with_multiple_with_ignoresingleparamuse_true,
        "allowSingleParamUse: false",
        r###"
                fun a(vararg a: String) {
                    /* no-op */
                }

                fun test() {
                    a("", "", "")
                }
            "###,
        0
    );
    typed_case!(
        does_report_vararg_call_used_with_spread_with_arrayof_type,
        "allowSingleParamUse: false",
        r###"
                fun a(vararg a: String) {
                    /* no-op */
                }

                fun test(arr: Array<String>) {
                    a(*arr)
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_when_a_function_is_in_ignorefunctioncall,
        "ignoreFunctionCall: ['foo.listOfChecked']",
        r###"
                package foo
                
                fun listOfChecked(a: String, b: String) = listOf(a, b)
                
                fun foo() {
                    listOfChecked("hello", "world")
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_when_a_function_is_in_ignorefunctioncall_for_specific_overload,
        "ignoreFunctionCall: ['kotlin.comparisons.maxOf(kotlin.Int, kotlin.Int, kotlin.Int)']",
        r###"
                fun foo() {
                    maxOf(1, 2, 3)
                }
            "###,
        0
    );
}
