//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/DoubleMutabilityForCollection.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DEFAULT_MUTABLE_TYPES: &[&str] = &[
    "kotlin.collections.MutableList",
    "kotlin.collections.MutableMap",
    "kotlin.collections.MutableSet",
    "java.util.ArrayList",
    "java.util.LinkedHashSet",
    "java.util.HashSet",
    "java.util.LinkedHashMap",
    "java.util.HashMap",
];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DoubleMutabilityForCollection",
            rule_set: "potential-bugs",
            description: "Using var with mutable collections or values leads to double mutability. Consider using val or immutable collection or value types.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(DoubleMutabilityForCollection { meta: meta.clone(), mutable_types: config.str_list_or("mutableTypes", DEFAULT_MUTABLE_TYPES), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct DoubleMutabilityForCollection {
    meta: RuleMeta,
    mutable_types: Vec<String>,
    /// detekt 1.23.8 reports `Entity.from(property)` (`DoubleMutabilityForCollection.visitProperty`
    /// of 1.23.8): the whole property, from its KDoc or first modifier.
    detekt1: bool,
}

impl Rule for DoubleMutabilityForCollection {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &p in ctx.nodes(PROPERTY) {
            if !t.is_var(p) {
                continue;
            }
            // `property.returnType.symbol?.classId?.asSingleFqName()`.
            let Some(fq) = sem.declaration(p).and_then(|s| s.return_type()).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { continue };
            if self.mutable_types.iter().any(|m| *m == fq) {
                let name = t.name(p).unwrap_or("");
                let message = format!("Variable {name} is declared as `var` with a mutable type {fq}. Consider using `val` or an immutable collection or value type");
                if self.detekt1 {
                    ctx.report(p, message);
                    continue;
                }
                // `Entity.from(valOrVarKeyword, property)`.
                match t.children(p).find(|c| matches!(t.kind(*c), VAR_KEYWORD | VAL_KEYWORD)) {
                    Some(k) => {
                        let n = t.node(k);
                        ctx.report_range(p, n.start, n.end, message);
                    }
                    None => ctx.report(p, message),
                }
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/DoubleMutabilityForCollectionSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_starts!(detects_var_declaration_with_mutable_list, "", r#"fun main() {
    var myList = mutableListOf(1, 2, 3)
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_mutable_list_in_kdoc, "", r#"fun main() {
    /**
    * This is list is important
    */
    var myList = mutableListOf(1, 2, 3)
}"#, [(5, 5)]);
    typed_starts!(detects_var_declaration_with_mutable_set, "", r#"fun main() {
    var mySet = mutableSetOf(1, 2, 3)
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_mutable_map, "", r#"fun main() {
    var myMap = mutableMapOf("answer" to 42)
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_arraylist, "", r#"fun main() {
    var myArrayList = ArrayList<Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_linkedhashset, "", r#"fun main() {
    var myLinkedHashSet = LinkedHashSet<Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_hashset, "", r#"fun main() {
    var myHashSet = HashSet<Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_linkedhashmap, "", r#"fun main() {
    var myLinkedHashMap = LinkedHashMap<String, Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_hashmap, "", r#"fun main() {
    var myHashMap = HashMap<String, Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_mutablestate_when_configured, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun main() {
    var myState = MutableState("foo")
}"#, [(3, 5)]);
    typed_starts!(detects_var_declaration_with_mutablestate_via_factory_function_when_configured, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun main() {
    var myState = mutableStateOf("foo")
}"#, [(4, 5)]);
    typed_starts!(detects_var_declaration_with_mutablestate_via_calculation_lambda_when_configured, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun <T> remember(calculation: () -> T): T = calculation()
fun main() {
    var myState = remember { mutableStateOf("foo") }
}"#, [(5, 5)]);
    typed_case!(does_not_detect_val_declaration_with_mutable_list, "", r#"fun main() {
    val myList = mutableListOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_mutable_set, "", r#"fun main() {
    val mySet = mutableSetOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_mutable_map, "", r#"fun main() {
    val myMap = mutableMapOf("answer" to 42)
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_arraylist, "", r#"fun main() {
    val myArrayList = ArrayList<Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_linkedhashset, "", r#"fun main() {
    val myLinkedHashSet = LinkedHashSet<Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_hashset, "", r#"fun main() {
    val myHashSet = HashSet<Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_linkedhashmap, "", r#"fun main() {
    val myLinkedHashMap = LinkedHashMap<String, Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_hashmap, "", r#"fun main() {
    val myHashMap = HashMap<String, Int>()
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_list, "", r#"fun main() {
    val myList = listOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_set, "", r#"fun main() {
    val mySet = setOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_map, "", r#"fun main() {
    val myMap = mapOf("answer" to 42)
}"#, 0);
    typed_case_ignored!("resolver gap: the symbol of a local delegated variable has the delegate type instead of the getValue type", does_not_detect_var_declaration_with_property_delegate, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun <T> remember(calculation: () -> T): T = calculation()
inline operator fun <T> MutableState<T>.getValue(thisObj: Any?, property: kotlin.reflect.KProperty<*>): T = state
inline operator fun <T> MutableState<T>.setValue(thisObj: Any?, property: kotlin.reflect.KProperty<*>, value: T) {
    this.state = value
}
fun main() {
    var myState by remember { mutableStateOf("foo") }
}"#, 0);
    typed_starts!(detects_var_declaration_with_mutable_list_2, "", r#"var myList = mutableListOf(1, 2, 3)"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_mutable_set_2, "", r#"var mySet = mutableSetOf(1, 2, 3)"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_mutable_map_2, "", r#"var myMap = mutableMapOf("answer" to 42)"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_arraylist_2, "", r#"var myArrayList = ArrayList<Int>()"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_linkedhashset_2, "", r#"var myLinkedHashSet = LinkedHashSet<Int>()"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_hashset_2, "", r#"var myHashSet = HashSet<Int>()"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_linkedhashmap_2, "", r#"var myLinkedHashMap = LinkedHashMap<String, Int>()"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_hashmap_2, "", r#"var myHashMap = HashMap<String, Int>()"#, [(1, 1)]);
    typed_starts!(detects_var_declaration_with_mutablestate_when_configured_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
var myState = MutableState("foo")"#, [(2, 1)]);
    typed_starts!(detects_var_declaration_with_mutablestate_via_factory_function_when_configured_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
var myState = mutableStateOf("foo")"#, [(3, 1)]);
    typed_starts!(detects_var_declaration_with_mutablestate_via_calculation_lambda_when_configured_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun <T> remember(calculation: () -> T): T = calculation()
var myState = remember { mutableStateOf("foo") }"#, [(4, 1)]);
    typed_case!(does_not_detect_val_declaration_with_mutable_list_2, "", r#"val myList = mutableListOf(1, 2, 3)"#, 0);
    typed_case!(does_not_detect_val_declaration_with_mutable_set_2, "", r#"val mySet = mutableSetOf(1, 2, 3)"#, 0);
    typed_case!(does_not_detect_val_declaration_with_mutable_map_2, "", r#"val myMap = mutableMapOf("answer" to 42)"#, 0);
    typed_case!(does_not_detect_val_declaration_with_arraylist_2, "", r#"val myArrayList = ArrayList<Int>()"#, 0);
    typed_case!(does_not_detect_val_declaration_with_linkedhashset_2, "", r#"val myLinkedHashSet = LinkedHashSet<Int>()"#, 0);
    typed_case!(does_not_detect_val_declaration_with_hashset_2, "", r#"val myHashSet = HashSet<Int>()"#, 0);
    typed_case!(does_not_detect_val_declaration_with_linkedhashmap_2, "", r#"val myLinkedHashMap = LinkedHashMap<String, Int>()"#, 0);
    typed_case!(does_not_detect_val_declaration_with_hashmap_2, "", r#"val myHashMap = HashMap<String, Int>()"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_list_2, "", r#"val myList = listOf(1, 2, 3)"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_set_2, "", r#"val mySet = setOf(1, 2, 3)"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_map_2, "", r#"val myMap = mapOf("answer" to 42)"#, 0);
    typed_case!(does_not_detect_var_declaration_with_property_delegate_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun <T> remember(calculation: () -> T): T = calculation()
inline operator fun <T> MutableState<T>.getValue(thisObj: Any?, property: kotlin.reflect.KProperty<*>): T = state
inline operator fun <T> MutableState<T>.setValue(thisObj: Any?, property: kotlin.reflect.KProperty<*>, value: T) {
    this.state = value
}
var myState by remember { mutableStateOf("foo") }"#, 0);
    typed_starts!(detects_var_declaration_with_mutable_list_2_2, "", r#"class MyClass {
    var myOtherList = mutableListOf(1, 2, 3)
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_mutable_set_2_2, "", r#"class MyClass {
    var mySet = mutableSetOf(1, 2, 3)
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_mutable_map_2_2, "", r#"class MyClass {
    var myMap = mutableMapOf("answer" to 42)
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_arraylist_2_2, "", r#"class MyClass {
    var myArrayList = ArrayList<Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_linkedhashset_2_2, "", r#"class MyClass {
    var myLinkedHashSet = LinkedHashSet<Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_hashset_2_2, "", r#"class MyClass {
    var myHashSet = HashSet<Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_linkedhashmap_2_2, "", r#"class MyClass {
    var myLinkedHashMap = LinkedHashMap<String, Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_hashmap_2_2, "", r#"class MyClass {
    var myHashMap = HashMap<String, Int>()
}"#, [(2, 5)]);
    typed_starts!(detects_var_declaration_with_mutablestate_when_configured_2_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
class MyClass {
    var myState = MutableState("foo")
}"#, [(3, 5)]);
    typed_starts!(detects_var_declaration_with_mutablestate_via_factory_function_when_configured_2_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
class MyClass {
    var myState = mutableStateOf("foo")
}"#, [(4, 5)]);
    typed_starts!(detects_var_declaration_with_mutablestate_via_calculation_lambda_when_configured_2_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun <T> remember(calculation: () -> T): T = calculation()
class MyClass {
    var myState = remember { mutableStateOf("foo") }
}"#, [(5, 5)]);
    typed_case!(does_not_detect_val_declaration_with_mutable_list_2_2, "", r#"class MyClass {
    val myList = mutableListOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_mutable_set_2_2, "", r#"class MyClass {
    val mySet = mutableSetOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_mutable_map_2_2, "", r#"class MyClass {
    val myMap = mutableMapOf("answer" to 42)
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_arraylist_2_2, "", r#"class MyClass {
    val myArrayList = ArrayList<Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_linkedhashset_2_2, "", r#"class MyClass {
    val myLinkedHashSet = LinkedHashSet<Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_hashset_2_2, "", r#"class MyClass {
    val myHashSet = HashSet<Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_linkedhashmap_2_2, "", r#"class MyClass {
    val myLinkedHashMap = LinkedHashMap<String, Int>()
}"#, 0);
    typed_case!(does_not_detect_val_declaration_with_hashmap_2_2, "", r#"class MyClass {
    val myHashMap = HashMap<String, Int>()
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_list_2_2, "", r#"class MyClass {
    val myList = listOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_set_2_2, "", r#"class MyClass {
    val mySet = setOf(1, 2, 3)
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_immutable_map_2_2, "", r#"class MyClass {
    val myMap = mapOf("answer" to 42)
}"#, 0);
    typed_case!(does_not_detect_var_declaration_with_property_delegate_2_2, "mutableTypes: ['MutableState']", r#"data class MutableState<T>(var state: T)
fun <T> mutableStateOf(value: T): MutableState<T> = MutableState(value)
fun <T> remember(calculation: () -> T): T = calculation()
inline operator fun <T> MutableState<T>.getValue(thisObj: Any?, property: kotlin.reflect.KProperty<*>): T = state
inline operator fun <T> MutableState<T>.setValue(thisObj: Any?, property: kotlin.reflect.KProperty<*>, value: T) {
    this.state = value
}
class MyClass {
    var myState by remember { mutableStateOf("foo") }
}"#, 0);

    #[test]
    fn detekt1_reports_the_whole_property() {
        let code = "class C {\n    /** Doc. */\n    private var list = mutableListOf(1)\n}\n";
        let Some(issues) = crate::rules::detekt::test_util::lint_typed_1x(super::provider(), "", code) else { return };
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(2, 5)]);
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", code).unwrap();
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(3, 13)]);
    }
}

