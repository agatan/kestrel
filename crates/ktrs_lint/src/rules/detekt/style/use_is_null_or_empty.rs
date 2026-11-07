//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseIsNullOrEmpty.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseIsNullOrEmpty, "UseIsNullOrEmpty", "style", "Use `isNullOrEmpty()` call instead of `x == null || x.isEmpty()`.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(BINARY_EXPRESSION) {
        if t.operation_token(e) != Some(OROR) {
            continue;
        }
        let (Some(left), Some(right)) = (t.binary_left(e), t.binary_right(e)) else { continue };
        if t.kind(left) != BINARY_EXPRESSION {
            continue;
        }
        let Some(null_checked) = null_checked_expression(t, sem, left) else { continue };
        let Some(size_checked) = size_checked_expression(t, sem, right) else { continue };
        if !is_simple_name_expression(t, null_checked) || !is_simple_name_expression(t, size_checked) {
            continue;
        }
        if t.node_text(null_checked) != t.node_text(size_checked) {
            continue;
        }
        let text = t.node_text(e);
        ctx.report(e, format!("This '{text}' can be replaced with 'isNullOrEmpty()' call"));
    }
});

use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

const COLLECTION_CLASSES: &[&str] = &[
    "kotlin.collections.List",
    "kotlin.collections.Set",
    "kotlin.collections.Collection",
    "kotlin.collections.Map",
    "kotlin.collections.MutableList",
    "kotlin.collections.MutableSet",
    "kotlin.collections.MutableCollection",
    "kotlin.collections.MutableMap",
];

fn is_simple_name_expression(t: &SyntaxTree, e: NodeId) -> bool {
    t.kind(e) == REFERENCE_EXPRESSION || (t.kind(e) == DOT_QUALIFIED_EXPRESSION && t.selector_expression(e).is_some_and(|s| t.kind(s) == REFERENCE_EXPRESSION))
}

fn null_checked_expression(t: &SyntaxTree, sem: Semantic<'_>, b: NodeId) -> Option<NodeId> {
    if t.operation_token(b) != Some(EQEQ) {
        return None;
    }
    let (left, right) = (t.binary_left(b), t.binary_right(b));
    let is_null = |e: Option<NodeId>| e.is_some_and(|e| t.node_text(e) == "null");
    let e = if is_null(right) {
        left
    } else if is_null(left) {
        right
    } else {
        None
    }?;
    // `isMarkedNullable || hasFlexibleNullability`.
    sem.expression_type(e).filter(|ty| ty.is_marked_nullable() || ty.is_flexible()).map(|_| e)
}

fn size_checked_expression(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> Option<NodeId> {
    match t.kind(e) {
        DOT_QUALIFIED_EXPRESSION => {
            let mut empty_checks: Vec<String> = COLLECTION_CLASSES.iter().map(|c| format!("{c}.isEmpty")).collect();
            empty_checks.push("kotlin.collections.isEmpty".into());
            empty_checks.push("kotlin.text.isEmpty".into());
            if !is_calling_any(t, sem, t.selector_expression(e), &empty_checks) {
                return None;
            }
            t.receiver_expression(e).filter(|r| is_collection_or_array_or_string(sem, *r))
        }
        BINARY_EXPRESSION => {
            if t.operation_token(e) != Some(EQEQ) {
                return None;
            }
            let (left, right) = (t.binary_left(e), t.binary_right(e));
            let text_is = |x: Option<NodeId>, s: &str| x.is_some_and(|x| t.node_text(x) == s);
            if text_is(right, "\"\"") {
                left.filter(|l| class_of(sem, *l).as_deref() == Some("kotlin.String"))
            } else if text_is(left, "\"\"") {
                right.filter(|r| class_of(sem, *r).as_deref() == Some("kotlin.String"))
            } else if text_is(right, "0") {
                left.and_then(|l| size_checked_equal_to_zero(t, sem, l))
            } else if text_is(left, "0") {
                right.and_then(|r| size_checked_equal_to_zero(t, sem, r))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn size_checked_equal_to_zero(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> Option<NodeId> {
    if t.kind(e) != DOT_QUALIFIED_EXPRESSION {
        return None;
    }
    let receiver = t.receiver_expression(e)?;
    let selector = t.selector_expression(e)?;
    if t.kind(selector) == CALL_EXPRESSION {
        let counts = ["kotlin.collections.count".to_owned(), "kotlin.text.count".to_owned()];
        if !is_collection_or_array_or_string(sem, receiver) || !is_calling_any(t, sem, Some(selector), &counts) {
            return None;
        }
    } else if t.node_text(selector) == "size" {
        if !is_collection_or_array(sem, receiver) {
            return None;
        }
    } else if t.node_text(selector) == "length" && class_of(sem, receiver).as_deref() != Some("kotlin.String") {
        return None;
    }
    Some(receiver)
}

/// `isCalling(callableIds)` with the short-name pre-check.
fn is_calling_any(t: &SyntaxTree, sem: Semantic<'_>, e: Option<NodeId>, fq_names: &[String]) -> bool {
    let Some(e) = e else { return false };
    let call = if t.kind(e) == CALL_EXPRESSION {
        e
    } else if t.kind(e) == DOT_QUALIFIED_EXPRESSION {
        match t.selector_expression(e).filter(|s| t.kind(*s) == CALL_EXPRESSION) {
            Some(c) => c,
            None => return false,
        }
    } else {
        return false;
    };
    let Some(callee) = t.callee_expression(call).map(|c| t.node_text(c)) else { return false };
    if !fq_names.iter().any(|f| f.rsplit('.').next() == Some(callee)) {
        return false;
    }
    let names: Vec<&str> = fq_names.iter().map(String::as_str).collect();
    is_calling(sem, call, &names)
}

/// `type?.symbol?.classId ?: type?.upperBoundIfFlexible()?.symbol?.classId`.
fn class_of(sem: Semantic<'_>, e: NodeId) -> Option<String> {
    let ty = sem.expression_type(e)?;
    ty.class_symbol().or_else(|| ty.upper_bound().class_symbol()).map(|s| s.fq_name())
}

fn is_collection_or_array_or_string(sem: Semantic<'_>, e: NodeId) -> bool {
    class_of(sem, e).is_some_and(|c| COLLECTION_CLASSES.contains(&c.as_str()) || c == "kotlin.Array" || c == "kotlin.String")
}

fn is_collection_or_array(sem: Semantic<'_>, e: NodeId) -> bool {
    class_of(sem, e).is_some_and(|c| COLLECTION_CLASSES.contains(&c.as_str()) || c == "kotlin.Array")
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseIsNullOrEmptySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(null_or_isempty, "", r#"fun test(x: List<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, ["This 'x == null || x.isEmpty()' can be replaced with 'isNullOrEmpty()' call"]);
    typed_case!(null_or_count_0, "", r#"fun test(x: List<Int>?) {
    if (x == null || x.count() == 0) return
}"#, 1);
    typed_case!(null_or_size_0, "", r#"fun test(x: List<Int>?) {
    if (x == null || x.size == 0) return
}"#, 1);
    typed_case!(flipped_null_check, "", r#"fun test(x: List<Int>?) {
    if (null == x || x.isEmpty()) return
}"#, 1);
    typed_case!(flipped_count_check, "", r#"fun test(x: List<Int>?) {
    if (x == null || 0 == x.count()) return
}"#, 1);
    typed_case!(flipped_size_check, "", r#"fun test(x: List<Int>?) {
    if (x == null || 0 == x.size) return
}"#, 1);
    typed_case!(chained_call, "", r#"class A {
    val t: String? = ""
}
fun test() {
    val a = A()
    if (a.t == null || a.t.length == 0) return
}"#, 1);
    typed_case!(chained_call_with_package_string, "", r#"fun test() {
    if (java.io.File.separator == null || java.io.File.separator.length == 0) return
}"#, 1);
    typed_case!(null_or_isempty_2, "", r#"fun test(x: Set<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_count_0_2, "", r#"fun test(x: Set<Int>?) {
    if (x == null || x.count() == 0) return
}"#, 1);
    typed_case!(null_or_size_0_2, "", r#"fun test(x: Set<Int>?) {
    if (x == null || x.size == 0) return
}"#, 1);
    typed_case!(null_or_isempty_2_2, "", r#"fun test(x: Collection<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_count_0_2_2, "", r#"fun test(x: Collection<Int>?) {
    if (x == null || x.count() == 0) return
}"#, 1);
    typed_case!(null_or_size_0_2_2, "", r#"fun test(x: Collection<Int>?) {
    if (x == null || x.size == 0) return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2, "", r#"fun test(x: Map<Int, String>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_count_0_2_2_2, "", r#"fun test(x: Map<Int, String>?) {
    if (x == null || x.count() == 0) return
}"#, 1);
    typed_case!(null_or_size_0_2_2_2, "", r#"fun test(x: Map<Int, String>?) {
    if (x == null || x.size == 0) return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2_2, "", r#"fun test(x: Array<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_count_0_2_2_2_2, "", r#"fun test(x: Array<Int>?) {
    if (x == null || x.count() == 0) return
}"#, 1);
    typed_case!(null_or_size_0_2_2_2_2, "", r#"fun test(x: Array<Int>?) {
    if (x == null || x.size == 0) return
}"#, 1);
    typed_case_ignored!("resolver gap: String.isEmpty() resolves to the JDK member of the mapped java.lang.String instead of kotlin.text.isEmpty", null_or_isempty_2_2_2_2_2, "", r#"fun test(x: String?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_count_0_2_2_2_2_2, "", r#"fun test(x: String?) {
    if (x == null || x.count() == 0) return
}"#, 1);
    typed_case!(null_or_length_0, "", r#"fun test(x: String?) {
    if (x == null || x.length == 0) return
}"#, 1);
    typed_case!(null_or_equal_empty_string, "", r#"fun test(x: String?) {
    if (x == null || x == "") return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2_2_2_2, "", r#"fun test(x: MutableList<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2_2_2_2_2, "", r#"fun test(x: MutableSet<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2_2_2_2_2_2, "", r#"fun test(x: MutableCollection<Int>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2_2_2_2_2_2_2, "", r#"fun test(x: MutableMap<Int, String>?) {
    if (x == null || x.isEmpty()) return
}"#, 1);
    typed_case!(null_or_isempty_2_2_2_2_2_2_2_2_2_2, "", r#"fun test(x: IntArray?) {
    if (x == null || x.isEmpty()) return
}"#, 0);
    typed_case!(null_or_count_0_2_2_2_2_2_2, "", r#"fun test(x: IntArray?) {
    if (x == null || x.count() == 0) return
}"#, 0);
    typed_case!(null_or_size_0_2_2_2_2_2, "", r#"fun test(x: IntArray?) {
    if (x == null || x.size == 0) return
}"#, 0);
    typed_case!(null_or_count_0_2_2_2_2_2_2_2, "", r#"fun test(x: Sequence<Int>?) {
    if (x == null || x.count() == 0) return
}"#, 0);
    typed_case!(different_variables, "", r#"fun test(x: List<Int>?, y: List<Int>) {
    if (x == null || y.isEmpty()) return
}"#, 0);
    typed_case!(not_null_check, "", r#"fun test(x: List<Int>?) {
    if (x != null && x.isEmpty()) return
}"#, 0);
    typed_case!(not_size_zero_check, "", r#"fun test(x: List<Int>?) {
    if (x == null || x.count() == 1) return
}"#, 0);
    typed_case!(not_null, "", r#"fun test(x: List<Int>) {
    if (x == null || x.isEmpty()) return
}"#, 0);
    typed_case!(var_class_member, "", r#"class Test {
    var x: List<Int>? = null

    fun test() {
        if (x == null || x?.count() == 0) return
    }
}"#, 0);

}
