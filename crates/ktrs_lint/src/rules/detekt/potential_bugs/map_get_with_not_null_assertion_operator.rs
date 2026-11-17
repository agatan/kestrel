//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/MapGetWithNotNullAssertionOperator.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

pub fn provider() -> crate::rule::RuleProvider {
    crate::rule::RuleProvider {
        meta: crate::rule::RuleMeta {
            id: "MapGetWithNotNullAssertionOperator",
            rule_set: "potential-bugs",
            description: "map.get() with not-null assertion operator (!!) can result in a NullPointerException. Consider usage of map.getValue(), map.getOrDefault() or map.getOrElse() instead.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| Box::new(MapGetWithNotNullAssertionOperator { meta: meta.clone(), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct MapGetWithNotNullAssertionOperator {
    meta: crate::rule::RuleMeta,
    /// detekt 1.23.8: [`is_map_get_1x`].
    detekt1: bool,
}

impl crate::rule::Rule for MapGetWithNotNullAssertionOperator {
    fn meta(&self) -> &crate::rule::RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut crate::rule::FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &e in ctx.nodes(POSTFIX_EXPRESSION) {
            if t.operation_token(e) == Some(EXCLEXCL) && if self.detekt1 { is_map_get_1x(t, sem, e) } else { is_map_get(t, sem, e) } {
                ctx.report(e, "map.get() with not-null assertion operator (!!)");
            }
        }
    }
}

/// detekt 1.23.8 `isMapGet()`: `baseExpression.getResolvedCall()?.resultingDescriptor?.fqNameSafe
/// == kotlin.collections.Map.get`. K1 names a fake override after the class it is in, so the
/// call's dispatch receiver is a `Map` itself, not a subtype (`MutableMap`, `HashMap`, ...).
fn is_map_get_1x(t: &ktrs_syntax::SyntaxTree, sem: ktrs_semantic::Semantic<'_>, postfix: ktrs_syntax::NodeId) -> bool {
    let Some(get) = t.unary_base(postfix).and_then(|b| sem.call(b)).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) else { return false };
    get.symbol().info().name == "get" && get.dispatch_receiver().and_then(|r| r.fq_name()).as_deref() == Some("kotlin.collections.Map")
}

/// `KtPostfixExpression.isMapGet()`.
fn is_map_get(t: &ktrs_syntax::SyntaxTree, sem: ktrs_semantic::Semantic<'_>, postfix: ktrs_syntax::NodeId) -> bool {
    let Some(base) = t.unary_base(postfix) else { return false };
    let receiver = match t.kind(base) {
        DOT_QUALIFIED_EXPRESSION => t
            .selector_expression(base)
            .filter(|s| t.kind(*s) == CALL_EXPRESSION && t.callee_expression(*s).is_some_and(|c| t.node_text(c) == "get"))
            .and_then(|_| t.receiver_expression(base)),
        ARRAY_ACCESS_EXPRESSION => t.children(base).find(|c| crate::psi::is_expression(t.kind(*c))),
        _ => None,
    };
    let Some(receiver) = receiver else { return false };
    // The receiver's callee (variable or function) declares a `Map` (sub)type.
    let Some(receiver_call) = sem.call(receiver) else { return false };
    if !receiver_call.symbol().return_type().is_some_and(|ty| ty.is_subtype_of("kotlin.collections.Map")) {
        return false;
    }
    let Some(get) = sem.call(base).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) else { return false };
    let symbol = get.symbol();
    let type_parameter_name = |ty: Option<ktrs_semantic::Type<'_>>| match ty.map(|t| t.kind()) {
        Some(ktrs_semantic::TypeKind::TypeParameter { name, .. }) => Some(name),
        _ => None,
    };
    let params = symbol.value_parameters();
    symbol.info().name == "get"
        && params.len() == 1
        && type_parameter_name(Some(sem.ty(params[0].ty))).as_deref() == Some("K")
        && type_parameter_name(symbol.return_type()).as_deref() == Some("V")
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/MapGetWithNotNullAssertionOperatorSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_map_get_operator_function_with_not_null_assertion_when_assigned, "", r#"fun f() {
    val map = emptyMap<Any, Any>()
    val value = map["key"]!!
}"#, 1);
    typed_case!(reports_map_get_with_not_null_assertion, "", r#"fun f() {
    val map = emptyMap<Any, Any>()
    val value = map.get("key")!!
}"#, 1);
    typed_case!(does_not_report_map_get_operator_function_call_without_not_null_assert, "", r#"fun f() {
    val map = emptyMap<String, String>()
    map["key"]
}"#, 0);
    typed_case!(does_not_report_map_getvalue_call, "", r#"fun f() {
    val map = emptyMap<String, String>()
    map.getValue("key")
}"#, 0);
    typed_case!(does_not_report_map_getordefault_call, "", r#"fun f() {
    val map = emptyMap<String, String>()
    map.getOrDefault("key", "")
}"#, 0);
    typed_case!(does_not_report_map_getorelse_call, "", r#"fun f() {
    val map = emptyMap<String, String>()
    map.getOrElse("key", { "" })
}"#, 0);
    typed_case!(reports_mutablemap_get_with_not_null_assertion, "", r#"fun f() {
    val map = mutableMapOf<String, String>()
    map.get("key")!!
}"#, 1);
    typed_case!(reports_mutablemap_get_operator_function_with_not_null_assertion, "", r#"fun f() {
    val map = mutableMapOf<String, String>()
    map["key"]!!
}"#, 1);
    typed_case!(reports_map_get_with_not_null_assertion_given_a_map_implementation, "", r#"fun f() {
    val map = LinkedHashMap<String, String>()
    map.get("key")!!
}"#, 1);
    typed_case!(reports_map_get_operator_function_with_not_null_assertion_given_a_map_implementation, "", r#"fun f() {
    val map = LinkedHashMap<String, String>()
    map["key"]!!
}"#, 1);
    typed_case!(reports_map_get_call_on_constructor_invocation, "", r#"fun f() {
    LinkedHashMap<String, String>().get("key")!!
}"#, 1);
    typed_case!(reports_map_get_operator_function_call_on_constructor_invocation, "", r#"fun f() {
    LinkedHashMap<String, String>()["key"]!!
}"#, 1);
    typed_case!(reports_map_get_call_on_function_invocation, "", r#"fun g(): Map<String, String> {
    return mapOf()
}
fun f() {
    g().get("key")!!
}"#, 1);
    typed_case!(reports_map_get_operator_function_call_on_function_invocation, "", r#"fun g(): Map<String, String> {
    return mapOf()
}
fun f() {
    g()["key"]!!
}"#, 1);
    typed_case!(does_not_report_get_function_calls_with_the_same_signature_on_non_map_types, "", r#"class Container<K, V> {
    fun get(key: K): V? = null
}
fun f() {
    val map = Container<String, String>()
    map.get("key")!!
}"#, 0);
    typed_case!(does_not_report_get_operator_function_calls_with_the_same_signature_on_non_map_types, "", r#"class Container<K, V> {
    operator fun get(key: K): V? = null
}
fun f() {
    val map = Container<String, String>()
    map["key"]!!
}"#, 0);
    typed_case!(does_not_report_get_function_calls_with_the_different_signature_on_map, "", r#"fun Map<*,*>.get(index: Int, offset: Int): Int? = null
fun f() {
    val map = mapOf<String, String>()
    map.get(0, 0)!!
}"#, 0);
    typed_case!(does_not_report_get_operator_function_calls_with_the_different_signature_on_map, "", r#"operator fun Map<*,*>.get(one: Int): Int? = null
fun f() {
    val map = mapOf<String, String>()
    map[0]!!
}"#, 0);

    /// detekt-cli 1.23.8 reports `a["x"]!!`, `a.get("x")!!` and `mapOf(...)["x"]!!` only.
    #[test]
    fn detekt1_reports_only_map_get_itself() {
        let code = r#"class Paths : java.util.LinkedHashMap<String, Int>()

class MyMap(m: Map<String, Int>) : Map<String, Int> by m

fun f(a: Map<String, Int>, b: MutableMap<String, Int>, c: HashMap<String, Int>, d: Paths, e: MyMap, g: java.util.HashMap<String, Int>) {
    println(a["x"]!!)
    println(b["x"]!!)
    println(c["x"]!!)
    println(d["x"]!!)
    println(e["x"]!!)
    println(a.get("x")!!)
    println(g["x"]!!)
    println(mapOf("x" to 1)["x"]!!)
}
"#;
        let Some(issues) = crate::rules::detekt::test_util::lint_typed_1x(super::provider(), "", code) else { return };
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(6, 13), (11, 13), (13, 13)]);
    }
}

