//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/DontDowncastCollectionTypes.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(DontDowncastCollectionTypes, "DontDowncastCollectionTypes", "potential-bugs", "Down-casting immutable collection types is breaking the collection contract.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    const MUTABLE: &[(&str, &[&str])] = &[
        ("kotlin.collections.List", &["kotlin.collections.MutableList", "java.util.ArrayList"]),
        ("kotlin.collections.Set", &["kotlin.collections.MutableSet", "java.util.LinkedHashSet", "java.util.HashSet"]),
        ("kotlin.collections.Map", &["kotlin.collections.MutableMap", "java.util.LinkedHashMap", "java.util.HashMap"]),
    ];
    let mut nodes: Vec<_> = ctx.nodes(IS_EXPRESSION).iter().chain(ctx.nodes(BINARY_WITH_TYPE)).copied().collect();
    nodes.sort();
    for e in nodes {
        let left = t.children(e).find(|c| crate::psi::is_expression(t.kind(*c)));
        let right = t.first_child_of_kind(e, TYPE_REFERENCE);
        let Some(left_class) = left.and_then(|l| sem.expression_type(l)).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { continue };
        let Some(right_class) = right.and_then(|r| sem.type_reference(r)).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { continue };
        let Some((_, mutables)) = MUTABLE.iter().find(|(l, _)| *l == left_class) else { continue };
        if !mutables.contains(&right_class.as_str()) {
            continue;
        }
        let left_name = left_class.rsplit('.').next().unwrap_or("");
        let right_name = right_class.rsplit('.').next().unwrap_or("");
        let mut message = format!("Down-casting from type {left_name} to {right_name} is risky.");
        if right_name.starts_with("Mutable") {
            message.push_str(&format!(" Use `to{right_name}()` instead."));
        }
        ctx.report(e, message);
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/DontDowncastCollectionTypesSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(detects_list_type_casts, "", r#"fun main() {
    val myList = listOf(1,2,3)
    val mutList = myList as MutableList<Int>
}"#, ["Down-casting from type List to MutableList is risky. Use `toMutableList()` instead."]);
    typed_messages!(detects_list_type_safe_casts, "", r#"fun main() {
    val myList : List<Int>? = null
    val mutList = myList as? MutableList<Int>
}"#, ["Down-casting from type List to MutableList is risky. Use `toMutableList()` instead."]);
    typed_messages!(detects_list_type_checks, "", r#"fun main() {
    val myList = listOf(1,2,3)
    if (myList is MutableList<Int>) {
        myList.add(4)
    }
}"#, ["Down-casting from type List to MutableList is risky. Use `toMutableList()` instead."]);
    typed_messages!(detects_set_type_casts, "", r#"fun main() {
    val mySet = setOf(1,2,3)
    val mutSet = mySet as MutableSet<Int>
}"#, ["Down-casting from type Set to MutableSet is risky. Use `toMutableSet()` instead."]);
    typed_messages!(detects_set_type_safe_casts, "", r#"fun main() {
    val mySet : Set<Int>? = null
    val mutSet = mySet as? MutableSet<Int>
}"#, ["Down-casting from type Set to MutableSet is risky. Use `toMutableSet()` instead."]);
    typed_messages!(detects_set_type_checks, "", r#"fun main() {
    val mySet = setOf(1,2,3)
    if (mySet is MutableSet<Int>) {
        mySet.add(4)
    }
}"#, ["Down-casting from type Set to MutableSet is risky. Use `toMutableSet()` instead."]);
    typed_messages!(detects_map_type_casts, "", r#"fun main() {
    val myMap = mapOf(1 to 2)
    val mutMap = myMap as MutableMap<Int, Int>
}"#, ["Down-casting from type Map to MutableMap is risky. Use `toMutableMap()` instead."]);
    typed_messages!(detects_map_type_safe_casts, "", r#"fun main() {
    val myMap : Map<Int, Int>? = null
    val mutMap = myMap as? MutableMap<Int, Int>
}"#, ["Down-casting from type Map to MutableMap is risky. Use `toMutableMap()` instead."]);
    typed_messages!(detects_map_type_checks, "", r#"fun main() {
    val myMap = mapOf(1 to 2)
    if (myMap is MutableMap<Int, Int>) {
        myMap[3] = 4
    }
}"#, ["Down-casting from type Map to MutableMap is risky. Use `toMutableMap()` instead."]);
    typed_case!(ignores_mutablelist_casts, "", r#"fun main() {
    val myList = mutableListOf(1,2,3)
    val mutList = myList as MutableList<Int>
}"#, 0);
    typed_case!(ignores_mutableset_casts, "", r#"fun main() {
    val mySet = mutableSetOf(1,2,3)
    val mutSet = mySet as MutableSet<Int>
}"#, 0);
    typed_case!(ignores_map_type_casts, "", r#"fun main() {
    val myMap = mutableMapOf(1 to 2)
    val mutMap = myMap as MutableMap<Int, Int>
}"#, 0);
    typed_messages!(detects_arraylist_type_casts, "", r#"fun main() {
    val myList = listOf(1,2,3)
    val mutList = myList as ArrayList<Int>
}"#, ["Down-casting from type List to ArrayList is risky."]);
    typed_messages!(detects_arraylist_type_safe_casts, "", r#"fun main() {
    val myList : List<Int>? = null
    val mutList = myList as? ArrayList<Int>
}"#, ["Down-casting from type List to ArrayList is risky."]);
    typed_messages!(detects_arraylist_type_checks, "", r#"fun main() {
    val myList = listOf(1,2,3)
    if (myList is ArrayList<Int>) {
        myList.add(4)
    }
}"#, ["Down-casting from type List to ArrayList is risky."]);
    typed_messages!(detects_linkedhashset_type_casts, "", r#"fun main() {
    val mySet = setOf(1,2,3)
    val mutSet = mySet as LinkedHashSet<Int>
}"#, ["Down-casting from type Set to LinkedHashSet is risky."]);
    typed_messages!(detects_linkedhashset_type_safe_casts, "", r#"fun main() {
    val mySet : Set<Int>? = null
    val mutSet = mySet as? LinkedHashSet<Int>
}"#, ["Down-casting from type Set to LinkedHashSet is risky."]);
    typed_messages!(detects_linkedhashset_type_checks, "", r#"fun main() {
    val mySet = setOf(1,2,3)
    if (mySet is LinkedHashSet<Int>) {
        mySet.add(4)
    }
}"#, ["Down-casting from type Set to LinkedHashSet is risky."]);
    typed_messages!(detects_hashset_type_casts, "", r#"fun main() {
    val mySet = setOf(1,2,3)
    val mutSet = mySet as HashSet<Int>
}"#, ["Down-casting from type Set to HashSet is risky."]);
    typed_messages!(detects_hashset_type_safe_casts, "", r#"fun main() {
    val mySet : Set<Int>? = null
    val mutSet = mySet as? HashSet<Int>
}"#, ["Down-casting from type Set to HashSet is risky."]);
    typed_messages!(detects_hashset_type_checks, "", r#"fun main() {
    val mySet = setOf(1,2,3)
    if (mySet is HashSet<Int>) {
        mySet.add(4)
    }
}"#, ["Down-casting from type Set to HashSet is risky."]);
    typed_messages!(detects_hashmap_type_casts, "", r#"fun main() {
    val myMap = mapOf(1 to 2)
    val mutMap = myMap as HashMap<Int, Int>
}"#, ["Down-casting from type Map to HashMap is risky."]);
    typed_messages!(detects_hashmap_type_safe_casts, "", r#"fun main() {
    val myMap : Map<Int, Int>? = null
    val mutMap = myMap as? HashMap<Int, Int>
}"#, ["Down-casting from type Map to HashMap is risky."]);
    typed_messages!(detects_hashmap_type_checks, "", r#"fun main() {
    val myMap = mapOf(1 to 2)
    if (myMap is HashMap<Int, Int>) {
        myMap[3] = 4
    }
}"#, ["Down-casting from type Map to HashMap is risky."]);
    typed_messages!(detects_linkedhashmap_type_casts, "", r#"fun main() {
    val myMap = mapOf(1 to 2)
    val mutMap = myMap as LinkedHashMap<Int, Int>
}"#, ["Down-casting from type Map to LinkedHashMap is risky."]);
    typed_messages!(detects_linkedhashmap_type_safe_casts, "", r#"fun main() {
    val myMap : Map<Int, Int>? = null
    val mutMap = myMap as? LinkedHashMap<Int, Int>
}"#, ["Down-casting from type Map to LinkedHashMap is risky."]);
    typed_messages!(detects_linkedhashmap_type_checks, "", r#"fun main() {
    val myMap = mapOf(1 to 2)
    if (myMap is LinkedHashMap<Int, Int>) {
        myMap[3] = 4
    }
}"#, ["Down-casting from type Map to LinkedHashMap is risky."]);

}
