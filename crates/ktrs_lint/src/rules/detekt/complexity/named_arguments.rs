//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/NamedArguments.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::typed_util::*;
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NamedArguments",
            rule_set: "complexity",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(NamedArguments {
                meta: m.clone(),
                config: c.clone(),
            })
        },
    }
}
struct NamedArguments {
    meta: RuleMeta,
    config: Config,
}
impl Rule for NamedArguments {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let config = &self.config;
        let allowed = config.int_or("allowedArguments", 3);
        let same = config.bool_or("ignoreArgumentsMatchingNames", false);
        let ignored: Vec<_> = crate::rules::detekt::common::values_with_reason(
            &self.meta,
            config,
            "ignoreMethods",
            &[],
        )
        .into_iter()
        .map(|v| {
            FunctionMatcher::from_signature(&v.value).unwrap_or_else(|| {
                crate::rules::detekt::common::invalid_config(
                    &self.meta,
                    "ignoreMethods",
                    format!("invalid function signature: {}", v.value),
                )
            })
        })
        .collect();
        let mut reported = Vec::new();
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if reported
                .iter()
                .any(|n| t.descendants(*n).any(|d| d == call))
            {
                continue;
            }
            let args: Vec<_> = t
                .value_arguments(call)
                .into_iter()
                .filter(|a| t.kind(*a) != LAMBDA_ARGUMENT)
                .collect();
            if args.len() as i64 <= allowed {
                continue;
            }
            let Some(c) = sem.call(call) else { continue };
            let sym = c.symbol();
            if matches!(
                sym.info().origin,
                ktrs_semantic::SymbolOrigin::JavaSource | ktrs_semantic::SymbolOrigin::JavaLibrary
            ) || ignored.iter().any(|m| m.matches(sem, sym))
            {
                continue;
            }
            let params = sym.value_parameters();
            let mut unnamed = 0;
            let mut spreads = 0;
            let mut vararg = false;
            for a in &args {
                if t.first_child_of_kind(*a, VALUE_ARGUMENT_NAME).is_some() {
                    continue;
                }
                let Some(e) = t.argument_expression(*a) else {
                    continue;
                };
                let Some(mapping) = c.arguments().iter().find(|m| m.node == e) else {
                    continue;
                };
                let Some(p) = params.get(mapping.parameter as usize) else {
                    continue;
                };
                if same && p.name == t.node_text(e) {
                    continue;
                }
                unnamed += 1;
                if mapping.is_spread {
                    spreads += 1
                } else if p.vararg_element.is_some() {
                    vararg = true
                }
            }
            if unnamed > 0 && spreads <= 1 && !vararg {
                ctx.report(call,format!("This function call has {} arguments. To call a function with more than {allowed} arguments you should set the name of each argument.",args.len()));
                reported.push(call);
            }
        }
    }
}

const DESCRIPTION: &str = "Named arguments are required for function calls with many arguments.";

// Port of upstream NamedArgumentsSpec.kt.
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        invocation_with_more_than_2_parameters_should_throw_error,
        "allowedArguments: 2",
        r###"
            fun sum(a: Int, b:Int, c:Int) {
                println(a + b + c)
            }
            fun call() {
                sum(1, 2, 3)
            }
        "###,
        1
    );
    typed_case!(
        function_invocation_with_more_than_2_parameters_should_not_throw_error_if_named,
        "allowedArguments: 2",
        r###"
            fun sum(a: Int, b:Int, c:Int) {
                println(a + b + c)
            }
            fun call() {
                sum(a = 1, b = 2, c = 3)
            }
        "###,
        0
    );
    typed_case!(
        invocation_with_more_than_2_parameters_should_throw_error_if_even_one_is_not_named,
        "allowedArguments: 2",
        r###"
            fun sum(a: Int, b:Int, c:Int) {
                println(a + b + c)
            }
            fun call() {
                sum(1, b = 2, c = 3)
            }
        "###,
        1
    );
    typed_case!(
        invocation_with_less_than_3_parameters_should_not_throw_error,
        "allowedArguments: 2",
        r###"
            fun sum(a: Int, b:Int) {
                println(a + b)
            }
            fun call() {
                sum(1, 2)
            }
        "###,
        0
    );
    typed_case!(
        invocation_with_less_than_3_named_parameters_should_not_throw_error,
        "allowedArguments: 2",
        r###"
            fun sum(a: Int, b:Int) {
                println(a + b)
            }
            fun call() {
                sum(a = 1, b = 2)
            }
        "###,
        0
    );
    typed_case!(
        constructor_invocation_with_more_than_3_non_named_parameters_should_throw_error,
        "allowedArguments: 2",
        r###"
            class C(val a: Int, val b:Int, val c:Int)
            
            val obj = C(1, 2, 3)
        "###,
        1
    );
    typed_case!(
        constructor_invocation_with_more_than_3_named_parameters_should_not_throw_error,
        "allowedArguments: 2",
        r###"
            class C(val a: Int, val b:Int, val c:Int)
            
            val obj = C(a = 1, b = 2, c= 3)
        "###,
        0
    );
    typed_case!(
        constructor_invocation_with_less_than_3_non_named_parameters_should_not_throw_error,
        "allowedArguments: 2",
        r###"
            class C(val a: Int, val b:Int)
            
            val obj = C(1, 2)
        "###,
        0
    );
    typed_case!(
        java_method_invocation_should_not_be_flagged,
        "allowedArguments: 2",
        r###"
            import java.time.LocalDateTime
            
            fun test() {
                LocalDateTime.of(2020, 3, 13, 14, 0, 0)
            }
        "###,
        0
    );
    typed_case!(
        invocation_with_varargs_should_not_be_flagged,
        "allowedArguments: 2",
        r###"
            fun foo(vararg i: Int) {}
            fun bar(a: Int, b: Int, c: Int, vararg s: String) {}
            fun test() {
                foo(1, 2, 3, 4, 5)
                bar(1, 2, 3, "a")
            }
        "###,
        0
    );
    typed_case!(
        invocation_with_spread_varargs_should_not_be_flagged,
        "allowedArguments: 2",
        r###"
            fun varargFun(str: String, vararg nums: Int) {}
            fun call() {
                val nums1 = intArrayOf(1, 2, 3)
                val nums2 = intArrayOf(4, 5, 6)
                val nums3 = intArrayOf(7, 8, 9)
                varargFun("a", *nums1, *nums2, *nums3)
            }
        "###,
        0
    );
    typed_case!(
        invocation_with_spread_operator_should_be_flagged,
        "allowedArguments: 2",
        r###"
            fun bar(a: Int, b: Int, c: Int, vararg s: String) {}
            fun test() {
                bar(1, 2, 3, *arrayOf("a"))
            }
        "###,
        1
    );
    typed_case!(
        inner_lambda_argument,
        "allowedArguments: 2",
        r###"
                fun foo(a: Int, b: Int, c: Int, block: ((Int) -> Int)) {}
                
                fun test() {
                    foo(a = 1, b = 2, c = 3, { it })
                }
            "###,
        1
    );
    typed_case!(
        outer_lambda_argument,
        "allowedArguments: 2",
        r###"
                fun foo(a: Int, b: Int, c: Int, block: ((Int) -> Int)) {}
                
                fun test() {
                    foo(a = 1, b = 2, c = 3) { it }
                }
            "###,
        0
    );
    typed_case!(
        unnamed_argument_and_outer_argument,
        "allowedArguments: 2",
        r###"
                fun foo(a: Int, b: Int, c: Int, block: ((Int) -> Int)) {}
                
                fun test() {
                    foo(a = 1, b = 2, 3) { it }
                }
            "###,
        1
    );
    typed_case!(
        does_not_count_lambda_argument,
        "threshold: 1",
        r###"
                fun test(n: Int) {
                    require(n == 2) { "N is not 2" }
                }
            "###,
        0
    );
    typed_case!(
        all_arguments_are_the_same_as_the_parameter_names,
        "allowedArguments: 2\nignoreArgumentsMatchingNames: true",
        r###"
                    fun foo(a: Int, b: Int, c: Int) {}
                    fun bar(a: Int, b: Int, c: Int) {
                        foo(a, b, c)
                    }
                "###,
        0
    );
    typed_case!(
        some_arguments_are_not_the_same_as_the_parameter_names,
        "allowedArguments: 2\nignoreArgumentsMatchingNames: true",
        r###"
                    fun foo(a: Int, b: Int, c: Int) {}
                    fun bar(a: Int, b: Int, c: Int) {
                        foo(a, c, b)
                    }
                "###,
        1
    );
    typed_case!(
        all_arguments_are_the_same_as_the_parameter_names_and_have_a_this_receiver,
        "allowedArguments: 2\nignoreArgumentsMatchingNames: true",
        r###"
                    class Baz {
                        private var b: Int = 42
                        fun foo(a: Int, b: Int, c: Int) {}
                        fun bar(a: Int, c: Int) {
                            foo(a, this.b, c)
                        }
                    }
                "###,
        1
    );
    typed_case!(
        all_arguments_are_the_same_as_the_parameter_names_and_have_a_it_receiver,
        "allowedArguments: 2\nignoreArgumentsMatchingNames: true",
        r###"
                    data class Baz(val b: Int)
                    fun foo(a: Int, b: Int, c: Int) {}
                    fun bar(a: Int, c: Int, baz: Baz?) {
                        baz?.let { foo(a, it.b, c) }
                    }
                "###,
        1
    );
    typed_case!(
        all_arguments_are_the_same_as_parameter_names,
        "allowedArguments: 2",
        r###"
                    fun foo(a: Int, b: Int, c: Int) {}
                    fun bar(a: Int, b: Int, c: Int) {
                        foo(a, b, c)
                    }
                "###,
        1
    );
    typed_case!(
        does_not_report_when_method_is_ignored,
        "allowedArguments: 0\nignoreMethods: ['kotlin.Pair.<init>']",
        r###"
                fun main() {
                    Pair(1, 2)
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_with_ignore_methods_config_is_present,
        "allowedArguments: 0\nignoreMethods: ['kotlin.Pair.<init>', 'kotlin.Triple.<init>']",
        r###"
                fun main() {
                    Pair(1, 2)
                }
            "###,
        0
    );
    typed_case!(
        reports_when_method_is_not_ignored,
        "allowedArguments: 0\nignoreMethods: ['kotlin.Pair.<init>']",
        r###"
                fun main() {
                    Triple(1, 2, 3)
                }
            "###,
        1
    );
}
