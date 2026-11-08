//! Port of detekt UseIfEmptyOrIfBlank.kt (Apache-2.0).
use crate::psi::Psi;
use ktrs_syntax::kind::SyntaxKind::*;
crate::simple_typed_rule!(
    UseIfEmptyOrIfBlank,
    "UseIfEmptyOrIfBlank",
    "style",
    "Use `ifEmpty` or `ifBlank` instead of `isEmpty` or `isBlank` to assign a default value.",
    false,
    |ctx, sem, _meta| {
        let t = ctx.tree;
        for &node in ctx.nodes(IF) {
            if t.parent(node).is_some_and(|p| t.kind(p) == ELSE) {
                continue;
            }
            let (Some(mut condition), Some(then), Some(other)) =
                (t.if_condition(node), t.if_then(node), t.if_else(node))
            else {
                continue;
            };
            if t.kind(other) == IF {
                continue;
            }
            let negated = t.kind(condition) == PREFIX_EXPRESSION;
            if negated {
                if t.operation_token(condition) != Some(EXCL) {
                    continue;
                }
                let Some(base) = t.unary_base(condition) else {
                    continue;
                };
                condition = base;
            }
            let call = if t.kind(condition) == DOT_QUALIFIED_EXPRESSION {
                t.selector_expression(condition)
            } else {
                Some(condition)
            };
            let Some(call) = call.filter(|&n| t.kind(n) == CALL_EXPRESSION) else {
                continue;
            };
            let Some(callee) = t.callee_expression(call) else {
                continue;
            };
            let name = t.node_text(callee);
            if !matches!(name, "isEmpty" | "isNotEmpty" | "isBlank" | "isNotBlank") {
                continue;
            }
            let Some(resolved) = sem.call(call) else {
                continue;
            };
            if resolved
                .symbol()
                .receiver_type()
                .and_then(|ty| ty.fq_name())
                .is_some_and(|fq| {
                    fq == "kotlin.Array" || fq.starts_with("kotlin.") && fq.ends_with("Array")
                })
            {
                continue;
            }
            let fq = resolved.fq_name();
            let replacement = match fq.as_str() {
                "kotlin.text.isBlank" | "kotlin.text.isNotBlank" => "ifBlank",
                "kotlin.text.isEmpty"
                | "kotlin.text.isNotEmpty"
                | "kotlin.collections.isNotEmpty"
                | "kotlin.String.isEmpty"
                | "kotlin.collections.List.isEmpty"
                | "kotlin.collections.Set.isEmpty"
                | "kotlin.collections.Map.isEmpty"
                | "kotlin.collections.Collection.isEmpty" => "ifEmpty",
                _ => continue,
            };
            let branch = if negated ^ name.starts_with("isNot") {
                then
            } else {
                other
            };
            let statements = if t.kind(branch) == BLOCK {
                t.block_statements(branch)
            } else {
                vec![branch]
            };
            if statements.len() != 1 {
                continue;
            }
            let value = statements[0];
            if t.kind(condition) == DOT_QUALIFIED_EXPRESSION {
                if !t
                    .receiver_expression(condition)
                    .is_some_and(|r| t.node_text(r) == t.node_text(value))
                {
                    continue;
                }
            } else if t.kind(value) != THIS_EXPRESSION {
                continue;
            }
            ctx.report(
                callee,
                format!("This '{name}' call can be replaced with '{replacement}'"),
            );
        }
    }
);

#[cfg(test)]
mod tests {
    use crate::{typed_case, typed_messages, typed_starts};
    // stringIsBlank
    typed_case!(
        upstream_1,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isBlank()) "John" else api.name
}"###,
        1
    );
    // stringIsNotBlank
    typed_case!(
        upstream_2,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isNotBlank())
        api.name
    else
        "John"
}"###,
        1
    );
    // stringIsEmpty
    typed_case!(
        upstream_3,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isEmpty()) "John" else api.name
}"###,
        1
    );
    // stringIsNotEmpty
    typed_case!(
        upstream_4,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isNotEmpty())
        api.name
    else
        "John"
}"###,
        1
    );
    // listIsEmpty
    typed_case!(
        upstream_5,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (list.isEmpty()) {
        listOf(1)
    } else {
        list
    }
}"###,
        1
    );
    // listIsNotEmpty
    typed_case!(
        upstream_6,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (list.isNotEmpty()) {
        list
    } else {
        listOf(1)
    }
}"###,
        1
    );
    // setIsEmpty
    typed_case!(
        upstream_7,
        "",
        r###"fun test(set: Set<Int>): Set<Int> {
    return if (set.isEmpty()) {
        setOf(1)
    } else {
        set
    }
}"###,
        1
    );
    // setIsNotEmpty
    typed_case!(
        upstream_8,
        "",
        r###"fun test(set: Set<Int>): Set<Int> {
    return if (set.isNotEmpty()) {
        set
    } else {
        setOf(1)
    }
}"###,
        1
    );
    // mapIsEmpty
    typed_case!(
        upstream_9,
        "",
        r###"fun test(map: Map<Int, Int>): Map<Int, Int> {
    return if (map.isEmpty()) {
        mapOf(1 to 2)
    } else {
        map
    }
}"###,
        1
    );
    // mapIsNotEmpty
    typed_case!(
        upstream_10,
        "",
        r###"fun test(map: Map<Int, Int>): Map<Int, Int> {
    return if (map.isNotEmpty()) {
        map
    } else {
        mapOf(1 to 2)
    }
}"###,
        1
    );
    // collectionIsEmpty
    typed_case!(
        upstream_11,
        "",
        r###"fun test(collection: Collection<Int>): Collection<Int> {
    return if (collection.isEmpty()) {
        listOf(1)
    } else {
        collection
    }
}"###,
        1
    );
    // collectionIsNotEmpty
    typed_case!(
        upstream_12,
        "",
        r###"fun test(collection: Collection<Int>): Collection<Int> {
    return if (collection.isNotEmpty()) {
        collection
    } else {
        listOf(1)
    }
}"###,
        1
    );
    // implicit receiver
    typed_case!(
        upstream_13,
        "",
        r###"fun String.test(): String {
    return if (isBlank()) {
        "foo"
    } else {
        this
    }
}"###,
        1
    );
    // default value block is not single statement
    typed_case!(
        upstream_14,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (list.isEmpty()) {
        println()
        listOf(1)
    } else {
        list
    }
}"###,
        1
    );
    // !isEmpty
    typed_case!(
        upstream_15,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (!list.isEmpty()) { // list.isNotEmpty()
        list
    } else {
        listOf(1)
    }
}"###,
        1
    );
    // !isNotEmpty
    typed_case!(
        upstream_16,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (!list.isNotEmpty()) { // list.isEmpty()
        listOf(1)
    } else {
        list
    }
}"###,
        1
    );
    // stringIsNulLOrBlank
    typed_case!(
        upstream_17,
        "",
        r###"class Api(val name: String?)

fun test(api: Api) {
    val name = if (api.name.isNullOrBlank()) "John" else api.name
}"###,
        0
    );
    // listIsNullOrEmpty
    typed_case!(
        upstream_18,
        "",
        r###"fun test2(list: List<Int>): List<Int> {
    return if (list.isNullOrEmpty()) {
        listOf(1)
    } else {
        list
    }
}"###,
        0
    );
    // arrayIsEmpty
    typed_case!(
        upstream_19,
        "",
        r###"fun test(arr: Array<String>): Array<String> {
    return if (arr.isEmpty()) {
        arrayOf("a")
    } else {
        arr
    }
}"###,
        0
    );
    // arrayIsNotEmpty
    typed_case!(
        upstream_20,
        "",
        r###"fun test(arr: Array<String>): Array<String> {
    return if (arr.isNotEmpty()) {
        arr
    } else {
        arrayOf("a")
    }
}"###,
        0
    );
    // intArrayIsEmpty
    typed_case!(
        upstream_21,
        "",
        r###"fun test(arr: IntArray): IntArray {
    return if (arr.isEmpty()) {
        intArrayOf(1)
    } else {
        arr
    }
}"###,
        0
    );
    // intArrayIsNotEmpty
    typed_case!(
        upstream_22,
        "",
        r###"fun test(arr: IntArray): IntArray {
    return if (arr.isNotEmpty()) {
        arr
    } else {
        intArrayOf(1)
    }
}"###,
        0
    );
    // else if
    typed_case!(
        upstream_23,
        "",
        r###"fun test(list: List<Int>, b: Boolean): List<Int> {
    return if (list.isEmpty()) {
        listOf(1)
    } else if (b) {
        listOf(2)
    } else {
        list
    }
}"###,
        0
    );
    // no else
    typed_case!(
        upstream_24,
        "",
        r###"fun test(list: List<Int>) {
    if (list.isEmpty()) {
        listOf(1)
    }
}"###,
        0
    );
    // not self value
    typed_case!(
        upstream_25,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (list.isEmpty()) {
        listOf(1)
    } else {
        list + list
    }
}"###,
        0
    );
    // self value block is not single statement
    typed_case!(
        upstream_26,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (list.isEmpty()) {
        listOf(1)
    } else {
        println()
        list
    }
}"###,
        0
    );
    // condition is binary expression
    typed_case!(
        upstream_27,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (list.isEmpty() == true) {
        listOf(1)
    } else {
        list
    }
}"###,
        0
    );
    typed_starts!(
        location_1,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isBlank()) "John" else api.name
}"###,
        [(4, 29)]
    );
    typed_messages!(
        message_1,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isBlank()) "John" else api.name
}"###,
        ["This 'isBlank' call can be replaced with 'ifBlank'"]
    );
    typed_starts!(
        location_2,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isNotBlank())
        api.name
    else
        "John"
}"###,
        [(4, 29)]
    );
    typed_messages!(
        message_2,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isNotBlank())
        api.name
    else
        "John"
}"###,
        ["This 'isNotBlank' call can be replaced with 'ifBlank'"]
    );
    typed_starts!(
        location_3,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isEmpty()) "John" else api.name
}"###,
        [(4, 29)]
    );
    typed_messages!(
        message_3,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isEmpty()) "John" else api.name
}"###,
        ["This 'isEmpty' call can be replaced with 'ifEmpty'"]
    );
    typed_starts!(
        location_4,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isNotEmpty())
        api.name
    else
        "John"
}"###,
        [(4, 29)]
    );
    typed_messages!(
        message_4,
        "",
        r###"class Api(val name: String)

fun test(api: Api) {
    val name = if (api.name.isNotEmpty())
        api.name
    else
        "John"
}"###,
        ["This 'isNotEmpty' call can be replaced with 'ifEmpty'"]
    );
    typed_messages!(
        message_15,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (!list.isEmpty()) { // list.isNotEmpty()
        list
    } else {
        listOf(1)
    }
}"###,
        ["This 'isEmpty' call can be replaced with 'ifEmpty'"]
    );
    typed_messages!(
        message_16,
        "",
        r###"fun test(list: List<Int>): List<Int> {
    return if (!list.isNotEmpty()) { // list.isEmpty()
        listOf(1)
    } else {
        list
    }
}"###,
        ["This 'isNotEmpty' call can be replaced with 'ifEmpty'"]
    );
}
