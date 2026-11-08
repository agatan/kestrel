//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ForbiddenNamedParam.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::values_with_reason;
use ktrs_syntax::kind::SyntaxKind::*;

use crate::rules::detekt::typed_util::FunctionMatcher;
fn methods(
    meta: &RuleMeta,
    config: &crate::config::Config,
) -> Vec<(FunctionMatcher, Option<String>)> {
    values_with_reason(meta, config, "methods", &[])
        .into_iter()
        .map(|v| {
            let matcher = FunctionMatcher::from_signature(&v.value).unwrap_or_else(|| {
                crate::rules::detekt::common::invalid_config(
                    meta,
                    "methods",
                    format!("invalid function signature: {}", v.value),
                )
            });
            (matcher, v.reason)
        })
        .collect()
}
fn display(m: &FunctionMatcher) -> String {
    match &m.parameters {
        Some(p) => format!("{}({})", m.fully_qualified_name, p.join(", ")),
        None => m.fully_qualified_name.clone(),
    }
}
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ForbiddenNamedParam",
            rule_set: "style",
            description: "Mark the methods/constructors where using named param is forbidden.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(ForbiddenNamedParam {
                meta: m.clone(),
                methods: methods(m, c),
            })
        },
    }
}
struct ForbiddenNamedParam {
    meta: RuleMeta,
    methods: Vec<(FunctionMatcher, Option<String>)>,
}
impl Rule for ForbiddenNamedParam {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &n in ctx.nodes(CALL_EXPRESSION) {
            if !t
                .value_arguments(n)
                .iter()
                .any(|a| t.argument_name(*a).is_some())
            {
                continue;
            }
            let Some(call) = sem.call(n) else { continue };
            for symbol in std::iter::once(call.symbol()).chain(call.symbol().all_overridden()) {
                if let Some((m, r)) = self.methods.iter().find(|(m, _)| m.matches(sem, symbol)) {
                    let name = display(m);
                    ctx.report(n,match r {Some(r)=>format!("The method `{name}` has been forbidden from using named param: {r}"),None=>format!("The method `{name}` has been forbidden from using named param in the detekt config.")});
                }
            }
        }
    }
}

// Port of ForbiddenNamedParamSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_typed, starts, text_locations, trim_indent};
    use crate::typed_case;
    typed_case!(
        case_1_should_report_nothing_when_methods_are_blank,
        "methods: [\"  \"]",
        r###"
            import java.lang.System
            fun main() {
                System.out.println("hello")
                println(message = "")
            }
        "###,
        0
    );
    typed_case!(
        case_2_should_report_nothing_when_methods_do_not_match,
        "methods: [\"kotlin.io.println(kotlin.Double)\"]",
        r###"
            fun main() {
                println(message = "hello")
            }
        "###,
        0
    );
    #[test]
    fn case_3_should_report_method_call_when_using_the_fully_qualified_name() {
        let code = trim_indent(
            r###"
            fun main() {
                println(message = "")
                println(message = 1)
                println(message = 1.0)
            }
        "###,
        );
        let issues = lint_typed(super::provider(), "methods: [\"kotlin.io.println\"]", &code)
            .expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 3, "{issues:#?}");
        assert_eq!(text_locations(&issues), vec![(17, 38), (43, 63), (68, 90)]);
    }
    #[test]
    fn case_4_should_report_method_call_when_using_the_fully_qualified_name_with_custom_reason() {
        let code = trim_indent(
            r###"
            fun main() {
                println(message = "")
                println(message = 1)
                println(message = 1.0)
            }
        "###,
        );
        let issues = lint_typed(
            super::provider(),
            "methods: [{value: \"kotlin.io.println\", reason: \"As it is self explanatory\"}]",
            &code,
        )
        .expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 3, "{issues:#?}");
        assert_eq!(text_locations(&issues), vec![(17, 38), (43, 63), (68, 90)]);
        assert_eq!(
            issues[0].finding.message,
            "The method `kotlin.io.println` has been forbidden from using named param: As it is self explanatory"
        );
    }
    typed_case!(
        case_5_should_report_nothing_when_not_using_named_param,
        "methods: [\"kotlin.io.println\"]",
        r###"
            fun main() {
                println("")
                println(1)
                println(1.0)
            }
        "###,
        0
    );
    typed_case!(case_6_should_report_only_method_using_named_param_when_using_just_method_name_without_full_signature, "methods: [\"kotlin.io.println\"]", r###"
            fun test() {
                kotlin.io.println()
                kotlin.io.println(message = "")
            }
        "###, 1);
    typed_case!(case_7_should_not_report_method_with_multiple_params_with_full_signature_matching_with_no_named_param, "methods: [\"kotlin.math.atan2(kotlin.Double, kotlin.Double)\"]", r###"
            import kotlin.math.atan2
            fun test() {
                val tan2 = atan2(1.0, 2.0)
            }
        "###, 0);
    #[test]
    fn case_8_should_report_method_with_multiple_params_with_full_signature_matching() {
        let code = trim_indent(
            r###"
            import kotlin.math.atan2
            fun test() {
                val tan2 = atan2(y = 1.0, x = 2.0)
            }
        "###,
        );
        let issues = lint_typed(
            super::provider(),
            "methods: [\"kotlin.math.atan2(kotlin.Double, kotlin.Double)\"]",
            &code,
        )
        .expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert_eq!(starts(&issues), vec![(3, 16)]);
    }
    typed_case!(
        case_9_should_report_method_with_one_named_param_with_full_signature_matching,
        "methods: [\"kotlin.math.atan2(kotlin.Double, kotlin.Double)\"]",
        r###"
            import kotlin.math.atan2
            fun test() {
                val tan21 = atan2(y = 1.0, 2.0)
                val tan22 = atan2(1.0, x = 2.0)
            }
        "###,
        2
    );
    #[test]
    fn case_10_should_report_method_with_array_argument() {
        let code = trim_indent(
            r###"
            package com.example

            fun arrayMethod(args: Array<Any>) = args.size

            fun test() {
                val s = arrayMethod(args = arrayOf("test"))
            }
        "###,
        );
        let issues = lint_typed(
            super::provider(),
            "methods: [\"com.example.arrayMethod(kotlin.Array)\"]",
            &code,
        )
        .expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert_eq!(starts(&issues), vec![(6, 13)]);
    }
    #[test]
    fn case_11_should_report_method_with_vararg_argument() {
        let code = trim_indent(
            r###"
            package com.example
            
            fun varargMethod(vararg args: Any) = args.size
            
            fun test() {
                val s = varargMethod(args = arrayOf("test"))
            }
        "###,
        );
        let issues = lint_typed(
            super::provider(),
            "methods: [\"com.example.varargMethod(vararg kotlin.Any)\"]",
            &code,
        )
        .expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert_eq!(starts(&issues), vec![(6, 13)]);
    }
    #[test]
    fn case_12_should_report_jvmstatic_method() {
        let code = trim_indent(
            r###"
            package com.example

            class TestClass {
                companion object {
                    @JvmStatic
                    fun staticMethod(int: Int) {}
                }
            }

            fun test() {
                TestClass.staticMethod(int = 1)
            }
        "###,
        );
        let issues = lint_typed(
            super::provider(),
            "methods: [\"com.example.TestClass.Companion.staticMethod(kotlin.Int)\"]",
            &code,
        )
        .expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert_eq!(starts(&issues), vec![(11, 15)]);
    }
    typed_case!(
        case_13_should_report_overriding_method_calls,
        "methods: [\"org.example.com.I.f\"]",
        r###"
            package org.example.com
            
            interface I {
                fun f(value: Int)
            }
            
            class C : I {
                override fun f(value: Int) {}
            }
            
            fun foo(i: I, c: C) {
                i.f(value = 1)
                c.f(value = 1)
            }
        "###,
        2
    );
    typed_case!(
        case_14_should_not_report_functions_with_lambda_params_when_using_trailing_lambda,
        "methods: [\"org.example.bar((kotlin.String) -> kotlin.String)\"]",
        r###"
            package org.example
            
            fun bar(b: (String) -> String) = Unit
            
            fun foo() {
                bar { "" }
            }
        "###,
        0
    );
    typed_case!(
        case_15_should_report_functions_with_lambda_params,
        "methods: [\"org.example.bar((kotlin.String) -> kotlin.String)\"]",
        r###"
            package org.example
            
            fun bar(b: (String) -> String) = Unit
            
            fun foo() {
                bar(b = { "" })
            }
        "###,
        1
    );
    typed_case!(
        case_16_should_report_extension_functions,
        "methods: [\"org.example.bar(kotlin.String, kotlin.Int)\"]",
        r###"
            package org.example
            
            fun String.bar(shift: Int) = Unit
            
            fun foo() {
                "".bar(shift = 0)
            }
        "###,
        1
    );
    typed_case!(
        case_17_raise_the_issue,
        "methods: [\"org.example.bar(T, U, kotlin.String)\"]",
        r###"
            package org.example
            
            fun <T, U> bar(a: T, b: U, c: String) = Unit
            
            fun foo() {
                bar(a = 1, b = "", c = "")
            }
        "###,
        1
    );
    typed_case!(
        case_18_doesn_t_raise_any_issue_because_the_generics_don_t_match,
        "methods: [\"org.example.bar(U, T, kotlin.String)\"]",
        r###"
            package org.example
            
            fun <T, U> bar(a: T, b: U, c: String) = Unit
            
            fun foo() {
                bar(a = 1, b = "", c = "")
            }
        "###,
        0
    );
    typed_case!(
        case_19_raise_the_issue,
        "methods: [\"org.example.bar(R, kotlin.String)\"]",
        r###"
            package org.example
            
            fun <R> R.bar(a: String) = Unit
            
            fun foo() {
                1.bar(a = "")
            }
        "###,
        1
    );
    typed_case!(
        case_20_doesn_t_raise_any_issue_because_the_type_doesn_t_match,
        "methods: [\"org.example.bar(kotlin.Int, kotlin.String)\"]",
        r###"
            package org.example
            
            fun <R> R.bar(a: String) = Unit
            
            fun foo() {
                1.bar(a = "")
            }
        "###,
        0
    );
    typed_case!(
        case_21_empty_constructor,
        "methods: [\"org.example.A.<init>\"]",
        r###"
                    package org.example

                    class A() {
                        constructor(a: Int) : this()
                        constructor(a: Int, b: Int) : this()
                    }
                    val a = A()
                "###,
        0
    );
    typed_case!(
        case_22_no_empty_constructor,
        "methods: [\"org.example.A.<init>\"]",
        r###"
                    package org.example

                    class A() {
                        constructor(a: Int) : this()
                        constructor(a: Int, b: Int) : this()
                    }
                    val a = A(a = 1)
                    val ab = A(a = 1, b = 1)
                "###,
        2
    );
    typed_case!(
        case_23_empty_constructor,
        "methods: [\"org.example.A.<init>()\"]",
        r###"
                    package org.example

                    class A() {
                        constructor(a: Int) : this()
                        constructor(a: Int, b: Int) : this()
                    }
                    val a = A()
                "###,
        0
    );
    typed_case!(
        case_24_no_empty_constructor,
        "methods: [\"org.example.A.<init>(kotlin.Int, kotlin.Int)\"]",
        r###"
                    package org.example

                    class A() {
                        constructor(a: Int) : this()
                        constructor(a: Int, b: Int) : this()
                    }
                    val a = A(a = 1, b = 1)
                "###,
        1
    );
    typed_case!(
        case_25_no_empty_constructor_with_only_one_named_param,
        "methods: [\"org.example.A.<init>(kotlin.Int, kotlin.Int)\"]",
        r###"
                    package org.example

                    class A() {
                        constructor(a: Int) : this()
                        constructor(a: Int, b: Int) : this()
                    }
                    val a = A(1, b = 1)
                "###,
        1
    );
    typed_case!(
        case_26_mismatched_no_empty_constructor,
        "methods: [\"org.example.A.<init>(kotlin.Int, kotlin.Int)\"]",
        r###"
                    package org.example

                    class A() {
                        constructor(a: Int) : this()
                        constructor(a: Int, b: Int) : this()
                    }
                    val a = A(a = 1)
                "###,
        0
    );
}
