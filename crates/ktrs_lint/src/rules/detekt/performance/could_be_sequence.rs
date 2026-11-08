//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/CouldBeSequence.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree, kind::SyntaxKind::*};
use std::collections::{HashMap, HashSet};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CouldBeSequence",
            rule_set: "performance",
            description: "Several chained collection operations that should be a sequence.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| {
            Box::new(CouldBeSequence {
                meta: meta.clone(),
                allowed_operations: config.int_or("allowedOperations", 2),
            })
        },
    }
}
struct CouldBeSequence {
    meta: RuleMeta,
    allowed_operations: i64,
}
impl Rule for CouldBeSequence {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut visited = HashSet::new();
        let mut sequence_functions = HashMap::new();
        // KtTreeVisitorVoid visits children before evaluating the call. Source order alone
        // visits outer calls first, so preserve upstream's postorder for nested chains.
        let mut calls = ctx.nodes(CALL_EXPRESSION).to_vec();
        calls.sort_by_key(|n| (t.node(*n).end, std::cmp::Reverse(n.0)));
        for call in calls {
            if visited.contains(&call) || !eligible(t, sem, call, &mut sequence_functions) {
                continue;
            }
            let mut count = 1;
            let mut next = next_call(t, call);
            while let Some(n) = next {
                visited.insert(n);
                if !eligible(t, sem, n, &mut sequence_functions) {
                    break;
                }
                count += 1;
                next = next_call(t, n);
            }
            if count > self.allowed_operations {
                let text = t.node_text(call);
                ctx.report(call, format!("{text} could be .asSequence().{text}"));
            }
        }
    }
}
fn eligible(
    t: &SyntaxTree,
    sem: Semantic<'_>,
    node: NodeId,
    cache: &mut HashMap<String, bool>,
) -> bool {
    if t.kind(node) != CALL_EXPRESSION || t.call_name(node) == Some("asSequence") {
        return false;
    }
    let Some(call) = sem.call(node) else {
        return false;
    };
    let info = call.symbol().info();
    if info.id.rsplit_once('/').map(|(package, _)| package) != Some("kotlin/collections") {
        return false;
    }
    *cache.entry(info.name.clone()).or_insert_with(|| {
        sem.top_level_callables("kotlin.sequences", &info.name)
            .iter()
            .any(|s| {
                s.return_type()
                    .and_then(|ty| ty.class_symbol())
                    .is_some_and(|s| s.fq_name() == "kotlin.sequences.Sequence")
            })
    })
}
fn next_call(t: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    let expression = match t.parent(node) {
        Some(p)
            if matches!(t.kind(p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
                && t.selector_expression(p) == Some(node) =>
        {
            p
        }
        _ => node,
    };
    let parent = t.parent(expression)?;
    if matches!(
        t.kind(parent),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
    ) && t.receiver_expression(parent) == Some(expression)
    {
        t.selector_expression(parent)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        long_collection_chain_should_be_sequence,
        "allowedOperations: 2",
        r#"
            val myCollection = listOf(1, 2, 3, 4, 5, 6, 7, 8)
            val processed = myCollection.filter {
                it % 2 == 0
            }.map {
                it*2
            }.filter {
                it > 5
            }
        "#,
        1
    );
    typed_case!(
        long_collection_chain_should_not_report_multiple_violations,
        "allowedOperations: 2",
        r#"
            val myCollection = listOf(1, 2, 3, 4, 5, 6, 7, 8)
            val processed = myCollection.filter {
                it % 2 == 0
            }.map {
                it*2
            }.filter {
                it > 5
            }.filterNot {
                it > 5
            }.mapNotNull {
                if (kotlin.random.Random.nextBoolean()) null else it
            }.map {
                if (kotlin.random.Random.nextBoolean()) null else it
            }.filterIndexed { index, _ ->
                index % 2 == 0
            }.filterIsInstance<Int>()
            .take(10)
            .takeWhile { true }
            .drop(1)
            .toList()
        "#,
        1
    );
    typed_case!(
        does_not_report_issue_for_amount_of_operations_that_are_exactly_the_allowed_number,
        "allowedOperations: 2",
        r#"
            val myCollection = listOf(1, 2, 3, 4, 5, 6, 7, 8)
            val processed = myCollection.filter {
                it % 2 == 0
            }.map {
                it*2
            }
        "#,
        0
    );
    typed_case!(
        one_collection_operation_should_not_trigger_rule,
        "allowedOperations: 2",
        r#"
            val myCollection = listOf(1, 2, 3, 4, 5, 6, 7, 8)
            val processed = myCollection.filter {
                it % 2 == 0
            }
        "#,
        0
    );
    typed_case!(
        sequence_operations_should_not_trigger_rule,
        "allowedOperations: 2",
        r#"
            val myCollection = listOf(1, 2, 3, 4, 5, 6, 7, 8)
            val processed = myCollection.asSequence().filter {
                it % 2 == 0
            }.map {
                it*2
            }.filter {
                it > 5
            }
        "#,
        0
    );
    typed_case!(
        sequence_should_not_trigger_rule,
        "allowedOperations: 2",
        r#"
            val mySequence = sequenceOf(1, 10, 4, 6, 8, 39)
            val processed = mySequence.filter {
                it % 2 == 0
            }.map {
                it*2
            }.filter {
                it > 5
            }.toList()
        "#,
        0
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_0,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .filterIsInstance<String>()
        "#,
        1
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_1,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .filterNot { true }
        "#,
        1
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_2,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .filterNotNull()
        "#,
        1
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_3,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .take(1)
        "#,
        1
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_4,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .drop(1)
        "#,
        1
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_5,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .takeWhile { true }
        "#,
        1
    );
    typed_case!(
        issue_8190_all_functions_should_be_accounted_for_6,
        "allowedOperations: 2",
        r#"
        val bar = listOf<String>("bar")
            .filter { it.length > 1}
            .map { "text" }
            .mapNotNull { it }
        "#,
        1
    );
    typed_case!(
        use_of_sequence_then_tolist_call_preceded_by_the_allowed_count_should_not_trigger_rule,
        "allowedOperations: 2",
        r#"
            val bar = listOf<String?>("bar")
                .asSequence()
                .filterIsInstance<String>()
                .filterNot { true }
                .filterNotNull()
                .take(1)
                .drop(1)
                .takeWhile { true }
                .toList()
                .takeLast(2)
                .mapNotNull { it }
        "#,
        0
    );
    typed_case!(two_long_chains_separated_by_methods_not_present_in_sequence_package_should_trigger_rule_two_times, "allowedOperations: 2", r#"
            val myCollection = listOf(1, 2, 3, 4, 5, 6, 7, 8)
            val processed = myCollection
                .filter {
                    it % 2 == 0
                }
                .map {
                    it * 2
                }
                .filter {
                    it > 5
                }
                .takeLast(2)
                .mapNotNull {
                    if (kotlin.random.Random.nextBoolean()) null else it
                }.map {
                    if (kotlin.random.Random.nextBoolean()) null else it
                }.filterIndexed { index, _ ->
                    index % 2 == 0
                }
                .takeLast(10)
                .toList()
        "#, 2);
    typed_case!(
        using_method_not_allowed_on_sequence_should_not_trigger_rule,
        "allowedOperations: 2",
        r#"
            val bar = listOf<String?>("bar")
                .takeLast(2)
                .takeLastWhile { true }
                .asReversed()
        "#,
        0
    );
    typed_case!(
        terminating_operator_should_not_be_sequence,
        "allowedOperations: 2",
        r#"
            fun main() {
                listOf(1, 2, 3)
                    .groupBy { "test" }
                    .map { (a, b) -> a to b }
                    .filter { (0..1).random() == 1  }
            }
        "#,
        0
    );
    typed_case!(
        long_list_after_terminal_operation_should_be_reported,
        "allowedOperations: 2",
        r#"
            fun main() {
                listOf(1, 2, 3)
                    .groupBy { "test" }
                    .map { (a, b) -> a to b }
                    .filter { (0..1).random() == 1  }
                    .take(2)
            }
        "#,
        1
    );
    typed_case!(
        using_assequence_after_allowed_number_of_operations_should_not_trigger_rule_8776,
        "allowedOperations: 2",
        r#"
            fun foo() = listOf<String?>("bar")
                .mapIndexed { index, it ->  it?.let { it + "_" + index } }
                .filterNotNull()
                .asSequence()
        "#,
        0
    );
    typed_case!(
        configured_operation_limit,
        "allowedOperations: 1",
        r#"
        val result = listOf(1).filter { true }.map { it }
    "#,
        1
    );
    typed_case!(
        foreign_functions_with_collection_names_are_not_eligible,
        "",
        r#"
        class Custom {
            fun filter(block: (Int) -> Boolean): Custom = this
            fun map(block: (Int) -> Int): Custom = this
        }
        val result = Custom().filter { true }.map { it }.filter { true }
    "#,
        0
    );
}
