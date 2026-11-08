//! Port of detekt UnnecessaryReversed.kt (Apache-2.0).
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
const SORT: &[&str] = &[
    "kotlin.collections.sortedBy",
    "kotlin.collections.sortedByDescending",
    "kotlin.collections.sorted",
    "kotlin.collections.sortedDescending",
];
const REVERSE: &[&str] = &[
    "kotlin.collections.reversed",
    "kotlin.collections.asReversed",
];
crate::simple_typed_rule!(
    UnnecessaryReversed,
    "UnnecessaryReversed",
    "style",
    "Use single sort operation instead of sorting followed by a reverse operation or vise-versa, eg. use `.sortedByDescending { .. }` instead of `.sortedBy { }.asReversed()`",
    false,
    |ctx, sem, meta| {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(id) = sem.call(call).map(|c| c.fq_name()) else {
                continue;
            };
        let opposite = if SORT.contains(&id.as_str()) {
                REVERSE
            } else if REVERSE.contains(&id.as_str()) {
                SORT
            } else {
                continue;
            };
            let Some(parent) = t.parent(call) else {
                continue;
            };
            let mut previous = Vec::new();
            collect_calls(t, parent, &mut previous);
            while previous.last() == Some(&call) {
                previous.pop();
            }
            let Some(&prior) = previous.iter().find(|&&c| {
                sem.call(c)
                    .is_some_and(|r| opposite.contains(&r.fq_name().as_str()))
            }) else {
                continue;
            };
            let Some(prior_id) = sem.call(prior).map(|c| c.fq_name()) else {
                continue;
            };
            let sorted = if SORT.contains(&prior_id.as_str()) {
                prior_id.as_str()
            } else {
                id.as_str()
            };
            let replacement = match sorted {
                "kotlin.collections.sortedBy" => "sortedByDescending",
                "kotlin.collections.sortedByDescending" => "sortedBy",
                "kotlin.collections.sorted" => "sortedDescending",
                "kotlin.collections.sortedDescending" => "sorted",
                _ => {
                    ctx.report(call, meta.description);
                    continue;
                }
            };
            let sequential = previous
                .last()
                .and_then(|&c| sem.call(c))
                .is_some_and(|c| c.fq_name() == prior_id);
            let name = id.rsplit('.').next().unwrap();
            let prior_name = prior_id.rsplit('.').next().unwrap();
            let message = if sequential {
                format!("Replace `{prior_name}().{name}()` by a single `{replacement}()`")
            } else {
                format!(
                    "Replace `{name}()` following `{prior_name}()` by a single `{replacement}() call`"
                )
            };
            ctx.report(call, message);
        }
    }
);
fn collect_calls(t: &SyntaxTree, node: NodeId, out: &mut Vec<NodeId>) {
    for child in t.child_nodes(node) {
        collect_calls(t, child, out);
    }
    if t.kind(node) == CALL_EXPRESSION {
        out.push(node);
    }
}

#[cfg(test)]
mod tests {
    use crate::{typed_case, typed_starts};
    // reports when sortedBy is followed by asReversed()
    typed_case!(
        upstream_1,
        "",
        r###"fun foo() {
 val bar = listOf(1, 2, 3)
  .sorted()
     .asReversed()
    }"###,
        1
    );
    // does not report single sort operation
    typed_case!(
        upstream_2,
        "",
        r###"fun foo() {
 val bar = listOf(1, 2, 3)
  .sorted()
  .map { }
}"###,
        0
    );
    // does not report single reverse operation
    typed_case!(
        upstream_3,
        "",
        r###"fun foo() {
 val bar = listOf(1, 2, 3)
  .reversed()
  .map { }
}"###,
        0
    );
    // reports when sortedBy is followed by reversed()
    typed_case!(
        upstream_4,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sorted()
        .reversed()
 }"###,
        1
    );
    // reports when reverse operation is followed by a sort
    typed_case!(
        upstream_5,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .reversed()
        .sorted()
 }"###,
        1
    );
    // reports when sortedDescending is followed by asReversed()
    typed_case!(
        upstream_6,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sortedDescending()
        .asReversed()
 }"###,
        1
    );
    // reports when sortedDescending is followed by reversed()
    typed_case!(
        upstream_7,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sortedDescending()
        .reversed()
 }"###,
        1
    );
    // reports when reverse operation is followed by a non immediate sort
    typed_case!(
        upstream_8,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .reversed()
        .map{ it * 2 }
        .sorted()
 }"###,
        1
    );
    // reports when sort operation is followed by a non immediate reverse
    typed_case!(
        upstream_9,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sorted()
        .map{ it * 2 }
        .reversed()
 }"###,
        1
    );
    typed_starts!(
        location_1,
        "",
        r###"fun foo() {
 val bar = listOf(1, 2, 3)
  .sorted()
     .asReversed()
    }"###,
        [(4, 7)]
    );
    typed_starts!(
        location_4,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sorted()
        .reversed()
 }"###,
        [(4, 10)]
    );
    typed_starts!(
        location_5,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .reversed()
        .sorted()
 }"###,
        [(4, 10)]
    );
    typed_starts!(
        location_6,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sortedDescending()
        .asReversed()
 }"###,
        [(4, 10)]
    );
    typed_starts!(
        location_7,
        "",
        r###"fun foo() {
    val bar = listOf(1, 2, 3)
        .sortedDescending()
        .reversed()
 }"###,
        [(4, 10)]
    );
}
