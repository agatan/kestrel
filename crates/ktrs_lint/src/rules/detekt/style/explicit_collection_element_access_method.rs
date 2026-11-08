//! Port of detekt ExplicitCollectionElementAccessMethod (detekt contributors, Apache-2.0),
//! v2.0.0-alpha.6. Modified: translated to Rust.
use crate::psi::Psi;
use ktrs_semantic::{Semantic, Symbol, SymbolOrigin};
use ktrs_syntax::{kind::SyntaxKind::*, NodeId, SyntaxTree};
crate::simple_typed_rule!(
    ExplicitCollectionElementAccessMethod,
    "ExplicitCollectionElementAccessMethod",
    "style",
    "Prefer usage of the indexed access operator [] for map element access or insert methods.",
    false,
    |ctx, sem, meta| {
        let t = ctx.tree;
        for &q in ctx.nodes(DOT_QUALIFIED_EXPRESSION) {
            let Some(call) = t
                .selector_expression(q)
                .filter(|n| t.kind(*n) == CALL_EXPRESSION)
            else {
                continue;
            };
            let Some(name) = t.callee_expression(call).map(|n| t.node_text(n)) else {
                continue;
            };
            let Some(c) = sem.call(call) else { continue };
            let function = c.symbol();
            let args = t.value_arguments(call);
            let recommended = match name {
                "get" => {
                    !args.is_empty()
                        && !args
                            .iter()
                            .any(|a| t.children(*a).any(|n| t.kind(n) == MUL))
                        && can_replace(sem, function, args.len())
                        && should_replace(function)
                }
                "set" => {
                    args.len() >= 2
                        && can_replace(sem, function, args.len())
                        && should_replace(function)
                        && unused_return(t, sem, call)
                }
                "put" => {
                    args.len() == 2
                        && function
                            .info()
                            .containing_class
                            .as_deref()
                            .and_then(|fq| sem.class_type(fq))
                            .is_some_and(|ty| ty.is_subtype_of("kotlin.collections.Map"))
                        && unused_return(t, sem, call)
                }
                _ => false,
            };
            if recommended {
                ctx.report(q, meta.description);
            }
        }
    }
);
fn can_replace(sem: Semantic<'_>, f: Symbol<'_>, n: usize) -> bool {
    if !f.info().modifiers.is_operator {
        return false;
    }
    let ps = f.value_parameters();
    let required = ps
        .iter()
        .filter(|p| p.vararg_element.is_none() && !p.has_default_value)
        .count();
    if n < required || (!ps.iter().any(|p| p.vararg_element.is_some()) && n > ps.len()) {
        return false;
    }
    f.type_parameters()
        .iter()
        .all(|tp| ps.iter().any(|p| sem.ty(p.ty).render() == tp.info().name))
}
fn should_replace(f: Symbol<'_>) -> bool {
    let i = f.info();
    !matches!(
        i.origin,
        SymbolOrigin::JavaSource | SymbolOrigin::JavaLibrary
    ) || matches!(
        i.containing_class.as_deref(),
        Some("java.util.ArrayList" | "java.util.HashMap" | "java.util.LinkedHashMap")
    )
}
fn unused_return(t: &SyntaxTree, sem: Semantic<'_>, call: NodeId) -> bool {
    let Some(q) = t.parent(call) else {
        return false;
    };
    let Some(b) = t.parent(q).filter(|n| t.kind(*n) == BLOCK) else {
        return false;
    };
    if let Some(f) = t.parent(b).filter(|n| t.kind(*n) == FUNCTION_LITERAL) {
        if t.block_statements(b).last() == Some(&q) {
            return sem
                .declaration(f)
                .and_then(|s| s.return_type())
                .is_some_and(|ty| ty.is_unit());
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        case_1_reports_map_element_access_with_get_method,
        "",
        r#"fun f() {
    val map = mapOf<String, String>()
    val value = map.get("key")
}"#,
        1
    );
    typed_case!(
        case_2_does_not_report_safe_map_element_access,
        "",
        r#"fun f() {
    val map = mapOf<String, String>()
    val value = map?.get("key")
}"#,
        0
    );
    typed_case!(
        case_3_reports_map_set_method_usage_with_unused_return_value,
        "",
        r#"fun f() {
    val map = mutableMapOf<String, String>()
    map.set("key", "value")
}"#,
        1
    );
    typed_case!(
        case_4_reports_map_put_method_usage_with_unused_return_value,
        "",
        r#"fun f() {
    val map = mutableMapOf<String, String>()
    map.put("key", "val")
}"#,
        1
    );
    typed_case!(
        case_5_does_not_report_map_put_method_usage_with_variable_assignment,
        "",
        r#"fun f() {
    val map = mutableMapOf<String, String>()
    val oldValue = map.put("key", "val")
}"#,
        0
    );
    typed_case!(
        case_6_does_not_report_map_put_method_usage_with_three_arguments,
        "",
        r#"class MyMap : java.util.HashMap<String, Int>() {
    fun put(key: String, key2: String, value: Int): Int {
        return value
    }
}
fun main() {
    val map = MyMap()
    map.put("a", "b", 1)
}"#,
        0
    );
    typed_case!(
        case_7_does_not_report_map_put_method_with_used_return_value,
        "",
        r#"fun f(): Boolean {
    val map = mutableMapOf<String, String>()
    return map.put("key", "val") == null
}"#,
        0
    );
    typed_case!(
        case_8_reports_map_element_access_with_get_method_of_non_abstract_map,
        "",
        r#"fun f() {
    val map = hashMapOf<String, String>()
    val value = map.get("key")
}"#,
        1
    );
    typed_case!(
        case_9_reports_map_element_insert_with_put_method_of_non_abstract_map,
        "",
        r#"fun f() {
    val map = hashMapOf<String, String>()
    map.put("key", "value")
}"#,
        1
    );
    typed_case!(
        case_10_reports_map_element_insert_with_put_method_of_non_abstract_map_2,
        "",
        r#"fun f() {
    val map = mapOf<String, String>()
    val value = map["key"]
}"#,
        0
    );
    typed_case!(
        case_11_reports_map_element_insert_with_put_method_of_non_abstract_map_3,
        "",
        r#"fun f() {
    val map = mutableMapOf<String, String>()
    map["key"] = "value"
}"#,
        0
    );
    typed_case!(
        case_12_reports_map_element_access_with_get_method_from_map_in_a_chain,
        "",
        r#"fun f() {
    val map = mapOf<String, String>()
    val value = listOf("1", "2").associateBy { it }.get("1")
}"#,
        1
    );
    typed_case!(
        case_13_reports_map_element_access_with_get_method_from_non_abstract_map,
        "",
        r#"fun f() {
    val map = linkedMapOf<String, String>()
    val value = map.get("key")
}"#,
        1
    );
    typed_case!(
        case_14_does_not_report_calls_on_implicit_receiver,
        "",
        r#"fun f() {
    val map = mapOf<String, Int>()
    with(map) { get("a") }
}"#,
        0
    );
    typed_case!(
        case_15_does_not_report_when_put_return_value_is_implicitly_used,
        "",
        r#"fun handlePutResultFromLambda(result: () -> String?) {
    println("Result = ${result()}")
}

fun handlePutResultDirectly(result: String?) {
    println("Result = $result")
}

fun main() {
    val map = mutableMapOf<Int, String>()
    handlePutResultFromLambda { map.put(123, "abc") }
    handlePutResultDirectly(map.put(123, "abc"))
}"#,
        0
    );
    typed_case!(
        case_16_reports_when_put_is_last_statement_in_unit_returning_lambda,
        "",
        r#"fun doSomething(action: () -> Unit) {
    action()
}

fun main() {
    val map = mutableMapOf<Int, String>()
    doSomething { map.put(123, "abc") }
}"#,
        1
    );
    typed_case!(
        case_17_reports_when_put_is_called_multiple_times_in_unit_returning_lambda,
        "",
        r#"fun doSomething(action: () -> Unit) {
    action()
}

fun main() {
    val map = mutableMapOf<Int, String>()
    doSomething { 
        map.put(123, "abc") 
        map.put(456, "def") 
        map.put(789, "ghi") 
    }
}"#,
        3
    );
    typed_case!(
        case_18_does_not_report_for_a_custom_map_type,
        "",
        r#"interface PersistentMap<K, V> : Map<K, V> {
    fun put(key: K, value: V): PersistentMap<K, V>
}

fun handlePutResultFromLambda(result: () -> PersistentMap<Int, String>) {
    println("Result = ${result()}")
}

fun handlePutResultDirectly(result: PersistentMap<Int, String>) {
    println("Result = $result")
}

fun main(map: PersistentMap<Int, String>) {
    handlePutResultFromLambda { map.put(123, "abc") }
    handlePutResultDirectly(map.put(456, "xyz"))
}"#,
        0
    );
    typed_case!(
        case_19_reports_list_element_access_with_get_method,
        "",
        r#"fun f() {
    val list = listOf<String>()
    val value = list.get(0)
}"#,
        1
    );
    typed_case!(
        case_20_reports_mutable_list_element_access_with_get_method,
        "",
        r#"fun f() {
    val list = mutableListOf<String>()
    val value = list.get(0)
}"#,
        1
    );
    typed_case!(
        case_21_reports_mutable_list_element_access_with_get_method_2,
        "",
        r#"fun f() {
    val list = listOf<String>()
    val value = list[0]
}"#,
        0
    );
    typed_case!(
        case_22_reports_element_access_with_get_method_of_non_abstract_list,
        "",
        r#"fun f() {
    val list = arrayListOf<String>()
    val value = list.get(0)
}"#,
        1
    );
    typed_case!(
        case_23_does_not_report_calls_on_implicit_receiver,
        "",
        r#"fun f() {
    val list = listOf<String>()
    val value = with(list) { get(0) }
}"#,
        0
    );
    typed_case!(
        case_24_reports_map_element_access_with_get_method,
        "",
        r#"fun f() {
    val map = java.util.HashMap<String, String>()
    val value = map.get("key")
}"#,
        1
    );
    typed_case!(
        case_25_reports_map_set_method_usage_with_unused_return_value,
        "",
        r#"fun f() {
    val map = java.util.HashMap<String, String>()
    map.set("key", "val")
}"#,
        1
    );
    typed_case!(
        case_26_reports_map_put_method_usage_with_unused_return_value,
        "",
        r#"fun f() {
    val map = java.util.HashMap<String, String>()
    map.put("key", "val")
}"#,
        1
    );
    typed_case!(
        case_27_reports_map_put_method_usage_with_unused_return_value_2,
        "",
        r#"fun f() {
    val map = java.util.HashMap<String, String>()
    val value = map["key"]
}"#,
        0
    );
    typed_case!(
        case_28_reports_map_put_method_usage_with_unused_return_value_3,
        "",
        r#"fun f() {
    val map = java.util.HashMap<String, String>()
    map["key"] = "value"
}"#,
        0
    );
    typed_case!(
        case_29_reports_map_element_access_with_get_method_from_map_in_a_chain,
        "",
        r#"fun f() {
    val map = java.util.HashMap<String, String>()
    val value = listOf("1", "2").associateBy { it }.get("1")
}"#,
        1
    );
    typed_case!(
        case_30_does_not_report_bytebuffer_get,
        "",
        r#"fun f(buffer: java.nio.ByteBuffer) {
    buffer.get(byteArrayOf(0x42))
}"#,
        0
    );
    typed_case!(
        case_31_does_not_report_field_get,
        "",
        r#"fun f(field: java.lang.reflect.Field) {
    val value = field.get(null) // access static field
}"#,
        0
    );
    typed_case!(
        case_32_reports_custom_get_operator,
        "",
        r#"class Custom { operator fun get(i: Int) = 42 }
fun f() {
    val custom = Custom()
    val value = custom.get(0)
}"#,
        1
    );
    typed_case!(
        case_33_does_not_report_non_operator_get_method,
        "",
        r#"class Custom { fun get(i: Int) = 42 }
fun f() {
    val custom = Custom()
    val value = custom.get(0)
}"#,
        0
    );
    typed_case!(
        case_34_reports_custom_set_operator_with_unused_return_value,
        "",
        r#"class Custom { operator fun set(key: String, value: String) {} }
fun f() {
    val custom = Custom()
    custom.set("key", "value")
}"#,
        1
    );
    typed_case!(
        case_35_does_not_report_non_operator_set_method,
        "",
        r#"class Custom { fun set(key: String, value: String) {} }
fun f() {
    val custom = Custom()
    custom.set("key", "value")
}"#,
        0
    );
    typed_case!(
        case_36_does_not_report_custom_get_operator_with_type_parameters,
        "",
        r#"class C {
    operator fun <T> get(key: String): List<T>? = null
}
fun test(c: C) {
    c.get<Int>("key")
}"#,
        0
    );
    typed_case!(
        case_37_does_not_report_with_spread_operator_to_spread_the_vararg,
        "",
        r#"class C {
    operator fun get(key: String, vararg objects: Int): String = ""
}
fun test(c: C) {
    val objects = listOf(0, 1).toIntArray()
    c.get("key", *objects)
}"#,
        0
    );
    typed_case!(
        case_38_does_not_report_with_spread_operator_to_spread_the_vararg_and_normal_parameter,
        "",
        r#"class C {
    operator fun get(key: String, vararg objects: Int): String = ""
}
fun test(c: C) {
    val objects = listOf(0, 1).toIntArray()
    c.get("key", 1, *objects)
}"#,
        0
    );
    typed_case!(
        case_39_does_not_report_with_spread_operator_to_spread_the_vararg_as_key,
        "",
        r#"class C {
    operator fun get(vararg objects: Int): String = objects.toString()
}
fun test(c: C) {
    val objects = listOf(0, 1).toIntArray()
    c.get(*objects)
}"#,
        0
    );
    typed_case!(
        case_40_does_not_report_with_normal_parameter_and_spread_operator_to_spread_the_vararg,
        "",
        r#"class C {
    operator fun get(key: String, vararg objects: Int): String = ""
}
fun test(c: C) {
    val objects = listOf(0, 1).toIntArray()
    c.get("key", *objects, 1)
}"#,
        0
    );
    typed_case!(
        case_41_does_report_with_no_value_is_passed_for_vararg_parameter,
        "",
        r#"class C {
    operator fun get(key: String, vararg objects: Int): String = ""
}
fun test(c: C) {
    c.get("key")
}"#,
        1
    );
    typed_case!(
        case_42_does_report_with_1_value_is_passed_for_vararg_parameter,
        "",
        r#"class C {
    operator fun get(key: String, vararg objects: Int): String = ""
}
fun test(c: C) {
    c.get("key", 1)
}"#,
        1
    );
    typed_case!(
        case_43_does_report_with_1_value_is_passed_for_vararg_parameter_as_key,
        "",
        r#"class C {
    operator fun get(vararg objects: Int): String = objects.toString()
}
fun test(c: C) {
    c.get(0)
}"#,
        1
    );
    typed_case!(
        case_44_reports_list_element_access_with_get_method,
        "",
        r#"fun f() {
    val list = java.util.ArrayList<String>()
    val value = list.get(0)
}"#,
        1
    );
    typed_case!(
        case_45_reports_list_element_access_with_get_method_2,
        "",
        r#"fun f() {
    val list = java.util.ArrayList<String>()
    val value = list[0]
}"#,
        0
    );
    typed_case!(
        case_46_does_not_crash_for_getter,
        "",
        r#"class A {
    val i: Int get() = 1 + 2
    val c: Char? get() = "".first() ?: throw IllegalArgumentException("getter")
}"#,
        0
    );
    typed_case!(
        case_47_does_not_crash_for_fluent_api,
        "",
        r#"val string = ""
    .toString()"#,
        0
    );
    typed_case!(
        case_48_does_not_report_put_on_unresolvable_code,
        "",
        r#"fun f() {
   val unknownType = UnknownType()
   val value = unknownType.put("answer", 42)
}"#,
        0
    );
    typed_case!(
        case_49_does_not_report_set_on_unresolvable_type,
        "",
        r#"fun f() {
    val property = UnknownProperty()
    property.set("value")
}"#,
        0
    );
    typed_case!(
        case_50_does_not_report_get_on_unresolvable_type,
        "",
        r#"fun f(): String {
    val provider = UnknownProvider()
    return provider.get()
}"#,
        0
    );
    typed_case!(
        case_51_reports_get_operator_with_default_parameter_called_without_that_argument,
        "",
        r#"class Custom {
    operator fun get(key: String, default: String = ""): String = default
}
fun f() {
    val custom = Custom()
    val value = custom.get("key")
}"#,
        1
    );
    typed_case!(
        case_52_reports_get_operator_with_default_parameter_called_with_all_arguments,
        "",
        r#"class Custom {
    operator fun get(key: String, default: String = ""): String = default
}
fun f() {
    val custom = Custom()
    val value = custom.get("key", "fallback")
}"#,
        1
    );
    typed_case!(
        case_53_does_not_report_for_put_functions_without_caller,
        "",
        r#"fun put() { }
fun f() {
    put()
}"#,
        0
    );
    #[test]
    fn case_54_does_not_report_setters_defined_in_java_which_are_unlikely_to_be_collection_accessors(
    ) {
        let code = r#"import com.example.fromjava.Rect
fun foo() {
    val rect = Rect()
    rect.set(0, 1)
    rect.set(0, 1, 2)
}"#;
        let java = r#"package com.example.fromjava;
public class Rect {
    public void set(int left, int top, int right) {}
    public void set(int left, int top) {}
}"#;
        let Some(issues) = crate::rules::detekt::test_util::lint_typed_named_files_with_language(
            super::provider(),
            "",
            code,
            &[("com/example/fromjava/Rect.java", java)],
            Default::default(),
        ) else {
            return;
        };
        assert!(
            issues.is_empty(),
            "{:?}",
            crate::rules::detekt::test_util::messages(&issues)
        );
    }
}
