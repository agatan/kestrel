//! Port of detekt ForbiddenMethodCall (v2.0.0-alpha.6), Apache-2.0.
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::{common::values_with_reason, typed_util::{FunctionMatcher, callable_fq_name_string}};
use ktrs_semantic::{Symbol, SymbolKind};
use ktrs_syntax::{NodeId, kind::SyntaxKind::*};
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "ForbiddenMethodCall", rule_set: "style", description: "Mark forbidden methods.", active_by_default: false, requires_types: true, autocorrect: false },
        create: |meta, config| Box::new(ForbiddenMethodCall { meta: meta.clone(), methods: values_with_reason(meta, config, "methods", &[
            ("kotlin.io.print", Some("print does not allow you to configure the output stream. Use a logger instead.")),
            ("kotlin.io.println", Some("println does not allow you to configure the output stream. Use a logger instead.")),
            ("java.math.BigDecimal.<init>(kotlin.Double)", Some("using `BigDecimal(Double)` can result in unexpected floating point precision behavior. Use `BigDecimal.valueOf(Double)` or `String.toBigDecimalOrNull()` instead.")),
            ("java.math.BigDecimal.<init>(kotlin.String)", Some("using `BigDecimal(String)` can result in a `NumberFormatException`. Use `String.toBigDecimalOrNull()`")),
            ("kotlin.system.measureTimeMillis", Some("It is marked as obsolete. Use `kotlin.time.measureTime` instead.")),
        ]).into_iter().map(|v| {
            let matcher = FunctionMatcher::from_signature(&v.value).unwrap_or_else(|| crate::rules::detekt::common::invalid_config(meta, "methods", format!("invalid function signature: {}", v.value)));
            (matcher, v.reason)
        }).collect() }),
    }
}
struct ForbiddenMethodCall { meta: RuleMeta, methods: Vec<(FunctionMatcher, Option<String>)> }
fn accessor_name(property: Symbol<'_>, accessor: Symbol<'_>, setter: bool) -> String {
    if property.kind() == SymbolKind::JavaSyntheticProperty { return accessor.fq_name() }
    let fq = property.fq_name();
    let (prefix, name) = fq.rsplit_once('.').map_or(("", fq.as_str()), |(p,n)| (p,n));
    let mut chars = name.chars();
    let name = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
    format!("{}{}{name}", if prefix.is_empty() { String::new() } else { format!("{prefix}.") }, if setter { "set" } else { "get" })
}
impl Rule for ForbiddenMethodCall {
    fn meta(&self) -> &RuleMeta { &self.meta }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic().filter(|_| !self.methods.is_empty()) else { return };
        let t = ctx.tree;
        for n in t.descendants(NodeId::ROOT) {
            let check = match t.kind(n) {
                CALL_EXPRESSION | OPERATION_REFERENCE => true,
                DOT_QUALIFIED_EXPRESSION => t.selector_expression(n).is_some_and(|s| t.kind(s) != CALL_EXPRESSION),
                REFERENCE_EXPRESSION => t.parent(n).is_some_and(|p| t.kind(p) == CALLABLE_REFERENCE_EXPRESSION),
                _ => false,
            };
            if !check { continue }
            let call = sem.call(n).or_else(|| t.parent(n).filter(|p| t.kind(*p) == CALLABLE_REFERENCE_EXPRESSION).and_then(|p| sem.call(p)));
            let Some(call) = call else { continue };
            for s in std::iter::once(call.symbol()).chain(call.symbol().all_overridden()) {
                let setter = t.parent(n).is_some_and(|p| t.kind(p) == BINARY_EXPRESSION && t.operation_token(p) == Some(EQ));
                let accessor = matches!(s.kind(), SymbolKind::Property | SymbolKind::JavaSyntheticProperty) && t.kind(n) != OPERATION_REFERENCE;
                let (target, name) = if accessor {
                    let Some(a) = s.property_accessor(setter) else { continue };
                    (a, Some(accessor_name(s, a, setter)))
                } else { (s, None) };
                // Accessors are matched by `name`, other callables by their fq name (built once).
                let name = name.unwrap_or_else(|| callable_fq_name_string(sem, target));
                let found = self.methods.iter().find(|(m, _)| if accessor { m.fully_qualified_name == name } else { m.matches_named(sem, target, &name) });
                if let Some((m, reason)) = found {
                    let display = match &m.parameters { Some(p) => format!("{}({})", m.fully_qualified_name, p.join(", ")), None => m.fully_qualified_name.clone() };
                    ctx.report(n, match reason { Some(r) => format!("The method `{display}` has been forbidden: {r}"), None => format!("The method `{display}` has been forbidden in the detekt config.") });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
use crate::typed_case;
typed_case!(case_1_should_report_kotlin_print_usages_by_default, "", r###"
            fun main() {
                print("3")
                println("4")
            }
        "###, 2);
typed_case!(case_2_should_report_nothing_when_methods_are_blank, "methods: [\"  \"]", r###"
            import java.lang.System
            fun main() {
                System.out.println("hello")
            }
        "###, 0);
typed_case!(case_3_should_report_nothing_when_methods_do_not_match, "methods: [\"java.lang.System.gc\"]", r###"
            import java.lang.System
            fun main() {
                System.out.println("hello")
            }
        "###, 0);
typed_case!(case_4_should_report_method_call_when_using_the_fully_qualified_name, "methods: [\"java.io.PrintStream.println\"]", r###"
            fun main() {
                java.lang.System.out.println("hello")
            }
        "###, 1);
typed_case!(case_5_should_report_method_call_when_not_using_the_fully_qualified_name, "methods: [\"java.io.PrintStream.println\"]", r###"
            import java.lang.System.out
            fun main() {
                out.println("hello")
            }
        "###, 1);
typed_case!(case_6_should_report_multiple_different_methods, "methods: [\"java.io.PrintStream.println\", \"java.lang.System.gc\"]", r###"
            import java.lang.System
            fun main() {
            System.out.println("hello")
                System.gc()
            }
        "###, 2);
typed_case!(case_7_should_report_equals_operator, "methods: [\"java.math.BigDecimal.equals\"]", r###"
            fun main() {
                java.math.BigDecimal(5.5) == java.math.BigDecimal(5.5)
            }
        "###, 1);
typed_case!(case_8_should_report_prefix_operator, "methods: [\"kotlin.Int.inc\"]", r###"
            fun test() {
                var i = 1
                ++i
            }
        "###, 1);
typed_case!(case_9_should_report_postfix_operator, "methods: [\"kotlin.Int.dec\"]", r###"
            fun test() {
                var i = 1
                i--
            }
        "###, 1);
typed_case!(case_10_should_report_both_methods_when_using_just_method_name_without_full_signature, "methods: [\"java.time.LocalDate.now\"]", r###"
            import java.time.Clock
            import java.time.LocalDate
            fun test() {
                val clock = Clock.systemUTC()
                val date = LocalDate.now()
                val date2 = LocalDate.now(clock)
            }
        "###, 2);
typed_case!(case_11_should_report_parameterless_method_when_full_signature_matches, "methods: [\"java.time.LocalDate.now()\"]", r###"
            import java.time.Clock
            import java.time.LocalDate
            fun test() {
                val clock = Clock.systemUTC()
                val date = LocalDate.now()
                val date2 = LocalDate.now(clock)
            }
        "###, 1);
typed_case!(case_12_should_report_method_with_param_when_full_signature_matches, "methods: [\"java.time.LocalDate.now(java.time.Clock)\"]", r###"
            import java.time.Clock
            import java.time.LocalDate
            fun test() {
                val clock = Clock.systemUTC()
                val date = LocalDate.now()
                val date2 = LocalDate.now(clock)
            }
        "###, 1);
typed_case!(case_13_should_report_method_with_multiple_params_when_full_signature_matches, "methods: [\"java.time.LocalDate.of(kotlin.Int, kotlin.Int, kotlin.Int)\"]", r###"
            import java.time.LocalDate
            fun test() {
                val date = LocalDate.of(2020, 1, 1)
            }
        "###, 1);
typed_case!(case_14_should_report_method_with_multiple_params_when_full_signature_matches_with_additional_spacing, "methods: [\"java.time.LocalDate.of(kotlin.Int,kotlin.Int,kotlin.Int)\"]", r###"
            import java.time.LocalDate
            fun test() {
                val date = LocalDate.of(2020, 1, 1)
            }
        "###, 1);
typed_case!(case_15_should_report_method_with_multiple_params_when_method_has_spaces_and_commas, "methods: [\"dev.detekt.rules.style.`some, test`()\"]", r###"
            package dev.detekt.rules.style
            
            fun `some, test`() = "String"
            
            fun test() {
                val s = `some, test`()
            }
        "###, 1);
typed_case!(case_16_should_report_method_with_default_params, "methods: [\"dev.detekt.rules.style.defaultParamsMethod(kotlin.String,kotlin.Int)\"]", r###"
            package dev.detekt.rules.style
            
            fun defaultParamsMethod(s:String, i:Int = 0) = s + i
            
            fun test() {
                val s = defaultParamsMethod("test")
            }
        "###, 1);
typed_case!(case_17_should_report_method_with_array_argument, "methods: [\"dev.detekt.rules.style.arrayMethod(kotlin.Array)\"]", r###"
            package dev.detekt.rules.style
            
            fun arrayMethod(args: Array<Any>) = args.size
            
            fun test() {
                val s = arrayMethod(arrayOf("test"))
            }
        "###, 1);
typed_case!(case_18_should_report_method_with_list_argument, "methods: [\"dev.detekt.rules.style.listMethod(kotlin.collections.List)\"]", r###"
            package dev.detekt.rules.style
            
            fun listMethod(args: List<Any>) = args.size
            
            fun test() {
                val s = listMethod(listOf("test"))
            }
        "###, 1);
typed_case!(case_19_should_report_method_with_vararg_argument, "methods: [\"dev.detekt.rules.style.varargMethod(vararg kotlin.String)\"]", r###"
            package dev.detekt.rules.style
            
            fun varargMethod(vararg args: Int) = args.size
            fun varargMethod(vararg args: String) = args.size
            
            fun test() {
                val s = varargMethod(1, 2)
                val r = varargMethod("test")
            }
        "###, 1);
typed_case!(case_20_should_report_companion_object_method, "methods: [\"dev.detekt.rules.style.TestClass.Companion.staticMethod()\"]", r###"
            package dev.detekt.rules.style
            
            class TestClass {
                companion object {
                    fun staticMethod() {}
                }
            }
            
            fun test() {
                TestClass.staticMethod()
            }
        "###, 1);
typed_case!(case_21_should_report_jvmstatic_method, "methods: [\"dev.detekt.rules.style.TestClass.Companion.staticMethod()\"]", r###"
            package dev.detekt.rules.style
            
            class TestClass {
                companion object {
                    @JvmStatic
                    fun staticMethod() {}
                }
            }
            
            fun test() {
                TestClass.staticMethod()
            }
        "###, 1);
typed_case!(case_22_should_report_overriding_method_calls, "methods: [\"org.example.com.I.f\"]", r###"
            package org.example.com
            
            interface I {
                fun f()
            }
            
            class C : I {
                override fun f() {}
            }
            
            fun foo(i: I, c: C) {
                i.f()
                c.f()
            }
        "###, 2);
typed_case!(case_23_should_report_interface_default_method, "methods: [\"java.util.Comparator.reversed\"]", r###"
            package org.example.com
            
            fun foo() {
                String.CASE_INSENSITIVE_ORDER.reversed()
            }
        "###, 1);
typed_case!(case_24_should_report_interface_default_method_in_a_derived_class, "methods: [\"java.util.Comparator.reversed\"]", r###"
            package org.example.com

            class SimpleComparator : Comparator<String> {
                override fun compare(p0: String?, p1: String?): Int {
                    return 0
                }
            }
            
            fun foo(i: SimpleComparator) {
                i.reversed()
            }
        "###, 1);
typed_case!(case_25_should_report_class_grandparent_interface_default_method_is_not_allowed, "methods: [\"java.util.Comparator.reversed\"]", r###"
            package org.example.com
            open class SimpleComparator : Comparator<String> {
                override fun compare(p0: String?, p1: String?): Int {
                    return 0
                }
            }

            class ComplexComparator : SimpleComparator() {
                override fun compare(p0: String?, p1: String?): Int {
                    return 0
                }
            }
            
            fun foo(bar1: ComplexComparator) {
                bar1.reversed()
                val bar2 = ComplexComparator()
                bar2.reversed()
            }
        "###, 2);
typed_case!(case_26_should_report_class_when_grandparent_default_interface_is_not_allowed_extending_other_class, "methods: [\"java.util.Comparator.reversed\"]", r###"
            package org.example.com
            open class Parent
            open class SimpleComparator : Parent(), Comparator<String> {
                override fun compare(p0: String?, p1: String?): Int {
                    return 0
                }
            }

            class ComplexComparator : SimpleComparator() {
                override fun compare(p0: String?, p1: String?): Int {
                    return 0
                }
            }
            
            fun foo() {
                val bar = ComplexComparator()
                bar.reversed()
            }
        "###, 1);
typed_case!(case_27_should_report_functions_with_lambda_params, "methods: [\"org.example.bar((kotlin.String) -> kotlin.String)\"]", r###"
            package org.example
            
            fun bar(b: (String) -> String) = Unit
            
            fun foo() {
                bar { "" }
            }
        "###, 1);
typed_case!(case_28_should_report_extension_functions, "methods: [\"org.example.bar(kotlin.String)\"]", r###"
            package org.example
            
            fun String.bar() = Unit
            
            fun foo() {
                "".bar()
            }
        "###, 1);
typed_case!(case_29_raise_the_issue, "methods: [\"org.example.bar(T, U, kotlin.String)\"]", r###"
            package org.example
            
            fun <T, U> bar(a: T, b: U, c: String) = Unit
            
            fun foo() {
                bar(1, "", "")
            }
        "###, 1);
typed_case!(case_30_it_doesn_t_raise_any_issue_because_the_generics_don_t_match, "methods: [\"org.example.bar(U, T, kotlin.String)\"]", r###"
            package org.example
            
            fun <T, U> bar(a: T, b: U, c: String) = Unit
            
            fun foo() {
                bar(1, "", "")
            }
        "###, 0);
typed_case!(case_31_raise_the_issue, "methods: [\"org.example.bar(R, kotlin.String)\"]", r###"
            package org.example
            
            fun <R> R.bar(a: String) = Unit
            
            fun foo() {
                1.bar("")
            }
        "###, 1);
typed_case!(case_32_it_doesn_t_raise_any_issue_because_the_type_doesn_t_match, "methods: [\"org.example.bar(kotlin.Int, kotlin.String)\"]", r###"
            package org.example
            
            fun <R> R.bar(a: String) = Unit
            
            fun foo() {
                1.bar("")
            }
        "###, 0);
typed_case!(case_33_forbid_the_one_without_receiver, "methods: [\"kotlin.runCatching(() -> R)\"]", r###"
            package org.example
            
            class A {
                fun foo() {
                    kotlin.runCatching {}
                    runCatching {}
                }
            }
        "###, 1);
typed_case!(case_34_forbid_the_one_with_receiver, "methods: [\"kotlin.runCatching(T, (T) -> R)\"]", r###"
            package org.example
            
            class A {
                fun foo() {
                    kotlin.runCatching {}
                    runCatching {}
                }
            }
        "###, 1);
typed_case!(case_35_should_report_java_getter_call, "methods: [\"java.util.Calendar.getFirstDayOfWeek\"]", r###"
                import java.util.Calendar
                
                fun main() {
                    val calendar = Calendar.getInstance()
                    val day = calendar.getFirstDayOfWeek()
                }
            "###, 1);
typed_case!(case_36_should_report_property_getters_call, "methods: [\"java.util.Calendar.getFirstDayOfWeek\"]", r###"
                import java.util.Calendar
                
                fun main() {
                    val calendar = Calendar.getInstance()
                    val day = calendar.firstDayOfWeek
                }
            "###, 1);
typed_case!(case_37_should_report_property_getters_call_used_without_property, "methods: [\"java.util.Calendar.getFirstDayOfWeek\"]", r###"
                fun foo() = run {
                    val calendar = java.util.Calendar.getInstance()
                    calendar.firstDayOfWeek
                }
            "###, 1);
typed_case!(case_38_should_not_report_property_getters_call_with_binary_expression_when_setter_is_configured, "methods: [\"java.util.Calendar.setFirstDayOfWeek\"]", r###"
                fun foo() = run {
                    val calendar = java.util.Calendar.getInstance()
                    calendar.firstDayOfWeek * 2
                }
            "###, 0);
typed_case!(case_39_should_report_property_getters_call_with_binary_expression, "methods: [\"java.util.Calendar.getFirstDayOfWeek\"]", r###"
                fun foo() = run {
                    val calendar = java.util.Calendar.getInstance()
                    calendar.firstDayOfWeek * 2
                }
            "###, 1);
typed_case!(case_40_should_report_property_getter_and_setter_call, "methods: [\"java.util.Calendar.getFirstDayOfWeek\", \"java.util.Calendar.setFirstDayOfWeek\"]", r###"
                import java.util.Calendar
                
                fun main() {
                    val calendar = Calendar.getInstance()
                    val day = calendar.firstDayOfWeek
                    calendar.firstDayOfWeek = 1
                }
            "###, 2);
typed_case!(case_41_should_report_getter_call, "methods: [\"kotlin.String.getLength()\", \"kotlin.collections.MutableList.getSize()\"]", r###"                
                fun foo() = "".length + mutableListOf<Int>().size
            "###, 2);
typed_case!(case_42_should_report_setter_call, "methods: [\"kotlinx.coroutines.flow.MutableStateFlow.setValue()\"]", r###"
                fun foo() {
                    val state = kotlinx.coroutines.flow.MutableStateFlow(0)
                    state.value = 1
                }
            "###, 1);
typed_case!(case_43_should_report_extension_getter_call, "methods: [\"kotlin.getCode(kotlin.Char)\"]", r###"                
                fun main() {
                    println('a'.code)
                }
            "###, 1);
typed_case!(case_44_should_report_custom_extension_setter_call, "methods: [\"setName(kotlin.collections.MutableList, kotlin.Any)\"]", r###"
                private var MutableList<Int>.name: Any
                    get() {
                        TODO()
                    }
                    set(value) {}
                fun foo() {
                    mutableListOf<Int>().name = ""
                    println(mutableListOf<Int>().name)
                }
            "###, 1);
typed_case!(case_45_should_report_custom_extension_getter_and_setter_call, "methods: [\"setName(kotlin.collections.MutableList, kotlin.Any)\", \"getName(kotlin.collections.MutableList)\"]", r###"
                private var MutableList<Int>.name: Any
                    get() {
                        TODO()
                    }
                    set(value) {}
                fun foo() {
                    mutableListOf<Int>().name = ""
                    println(mutableListOf<Int>().name)
                }
            "###, 2);
typed_case!(case_46_should_report_overridden_getter_and_setter_call, "methods: [\"B.setA(kotlin.Int)\", \"B.getA()\"]", r###"
                interface A {
                    var a: Int
                }
                class B : A {
                    override var a: Int
                        get() = 0
                        set(value) {}
            
                }
                fun foo() = run {
                    B().a = -1
                    B().a
                }
            "###, 2);
typed_case!(case_47_should_report_overridden_getter_and_setter_call_configured_from_interface, "methods: [\"A.setA(kotlin.Int)\", \"A.getA()\"]", r###"
                interface A {
                    var a: Int
                }
                class B : A {
                    override var a: Int
                        get() = 0
                        set(value) {}
            
                }
                fun foo() = run {
                    B().a = -1
                    B().a
                }
            "###, 2);
typed_case!(case_48_should_report_data_class_property_call_8826, "methods: [\"org.example.Something.getMore\"]", r###"
                package org.example

                data class Something(val more: String)        
                
                fun main() {
                    val something = Something("still")
                    val more = something.more
                }
            "###, 1);
typed_case!(case_49_should_report_property_setters_call, "methods: [\"java.util.Calendar.setFirstDayOfWeek\"]", r###"
            import java.util.Calendar
            
            fun main() {
                val calendar = Calendar.getInstance()
                calendar.firstDayOfWeek = 1
            }
        "###, 1);
typed_case!(case_50_should_report_reference_call, "methods: [\"java.util.Calendar.compareTo\"]", r###"
            import java.util.Calendar
            
            fun main() {
                val calendar = Calendar.getInstance()
                calendar.let(calendar::compareTo)
            }
        "###, 1);
typed_case!(case_51_empty_constructor, "methods: [\"java.util.Date.<init>\"]", r###"
                    import java.util.Date
                    
                    val a = Date()
                "###, 1);
typed_case!(case_52_no_empty_constructor, "methods: [\"java.util.Date.<init>\"]", r###"
                    import java.util.Date
                    
                    val a = Date(2022, 8 ,7)
                "###, 1);
typed_case!(case_53_empty_constructor, "methods: [\"java.util.Date.<init>()\"]", r###"
                    import java.util.Date
                    
                    val a = Date()
                "###, 1);
typed_case!(case_54_no_empty_constructor, "methods: [\"java.util.Date.<init>(kotlin.Int, kotlin.Int, kotlin.Int)\"]", r###"
                    import java.util.Date
                    
                    val a = Date(2022, 8 ,7)
                "###, 1);
typed_case!(case_55_should_report_bigdecimal_double_constructor_usages_by_default, "", r###"
                    import java.math.BigDecimal

                    val x = BigDecimal(3.14)
                "###, 1);
typed_case!(case_56_should_report_when_using_bigdecimal_string_constructor, "", r###"
                    import java.math.BigDecimal

                    val x = BigDecimal("3.14")
                "###, 1);
typed_case!(case_57_should_not_report_when_using_tobigdecimalornull_method, "", r###"
                    val x = "3.14".toBigDecimalOrNull()
                "###, 0);
typed_case!(case_58_should_report_nothing_when_using_bigdecimal_int_constructor, "", r###"
                    import java.math.BigDecimal

                    val x = BigDecimal(3)
                "###, 0);
}
