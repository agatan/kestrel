//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseSumOfInsteadOfFlatMapSize.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UseSumOfInsteadOfFlatMapSize, "UseSumOfInsteadOfFlatMapSize", "style", "Use `sumOf` instead of `flatMap` and `size/count` calls", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        let Some(callee_text) = t.callee_expression(call).map(|c| t.node_text(c)) else { continue };
        if !is_calling(sem, call, &["kotlin.collections.flatMap", "kotlin.collections.flatten"]) {
            continue;
        }
        // `getQualifiedExpressionForSelectorOrThis()` and the next selector.
        let receiver = t.parent(call).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.selector_expression(*p) == Some(call)).unwrap_or(call);
        let Some(selector) = t.parent(receiver).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.receiver_expression(*p) == Some(receiver)).and_then(|q| t.selector_expression(q)) else { continue };
        let is_size_or_count = if t.kind(selector) == REFERENCE_EXPRESSION && t.node_text(selector) == "size" {
            sem.expression_type(receiver).is_some_and(|ty| ty.is_subtype_of("kotlin.collections.List"))
        } else {
            t.kind(selector) == CALL_EXPRESSION && is_calling(sem, selector, &["kotlin.collections.count"])
        };
        if !is_size_or_count {
            continue;
        }
        let selector_text = if t.kind(selector) == CALL_EXPRESSION { t.callee_expression(selector).map(|c| t.node_text(c)).unwrap_or("") } else { t.node_text(selector) };
        ctx.report(call, format!("Use 'sumOf' instead of '{callee_text}' and '{selector_text}'"));
    }
});

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseSumOfInsteadOfFlatMapSizeSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(reports_flatmap_and_size, "", r#"fun test(list: List<Foo>) {
    list.flatMap { it.foo }.size
}
class Foo(val foo: List<Int>)"#, ["Use 'sumOf' instead of 'flatMap' and 'size'"]);
    typed_messages!(reports_flatmap_and_count, "", r#"fun test(list: List<Foo>) {
    list.flatMap { it.foo }.count()
}
class Foo(val foo: List<Int>)"#, ["Use 'sumOf' instead of 'flatMap' and 'count'"]);
    typed_messages!(reports_flatmap_and_count_with_a_argument, "", r#"fun test(list: List<Foo>) {
    list.flatMap { it.foo }.count { it > 2 }
}
class Foo(val foo: List<Int>)"#, ["Use 'sumOf' instead of 'flatMap' and 'count'"]);
    typed_messages!(reports_flatten_and_size, "", r#"fun test(list: List<List<Int>>) {
    list.flatten().size
}
class Foo(val foo: List<Int>)"#, ["Use 'sumOf' instead of 'flatten' and 'size'"]);
    typed_case!(reports_flatmap_and_size_on_nullable_list, "", r#"fun test(list: List<Foo>?) {
    list?.flatMap { it.foo }?.size
}
class Foo(val foo: List<Int>)"#, 1);
    typed_case!(reports_flatmap_and_size_on_implicit_list_receiver, "", r#"fun List<Foo>.test() {
    flatMap { it.foo }.size
    sumOf { it.foo.size }
}
class Foo(val foo: List<Int>)"#, 1);
    typed_case!(reports_flatmap_and_count_on_set, "", r#"fun test(set: Set<Bar>) {
    set.flatMap { it.bar }.count()
}
class Bar(val bar: Set<Int>)"#, 1);
    typed_case!(does_not_report_flatmap, "", r#"fun test(list: List<Foo>) {
    list.flatMap { it.foo }
}
class Foo(val foo: List<Int>)"#, 0);
    typed_case!(does_not_report_flatmap_and_first, "", r#"fun test(list: List<Foo>) {
    list.flatMap { it.foo }.first()
}
class Foo(val foo: List<Int>)"#, 0);
    typed_case!(does_not_report_flatten, "", r#"fun test(list: List<List<Int>>) {
    list.flatten()
}
class Foo(val foo: List<Int>)"#, 0);
    typed_case!(does_not_report_flatten_and_last, "", r#"fun test(list: List<List<Int>>) {
    list.flatten().last()
}
class Foo(val foo: List<Int>)"#, 0);

}
