//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/BracesOnWhenStatements.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part3::BracePolicy;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BracesOnWhenStatements",
            rule_set: "style",
            description: "Braces do not comply with the specified policy",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(BracesOnWhenStatements {
                meta: meta.clone(),
                single_line: BracePolicy::from_config(meta, config, "singleLine", "necessary"),
                multi_line: BracePolicy::from_config(meta, config, "multiLine", "consistent"),
            })
        },
    }
}

struct BracesOnWhenStatements {
    meta: RuleMeta,
    single_line: BracePolicy,
    multi_line: BracePolicy,
}

impl Rule for BracesOnWhenStatements {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &when in ctx.nodes(WHEN) {
            let entries: Vec<NodeId> = t.children_of_kind(when, WHEN_ENTRY).collect();
            // A branch is multi-line when anything after its arrow contains a line break.
            let is_multi_line = entries.iter().any(|e| {
                t.first_child_of_kind(*e, ARROW)
                    .is_some_and(|arrow| t.text()[t.node(arrow).end as usize..t.node(*e).end as usize].contains('\n'))
            });
            let policy = if is_multi_line { self.multi_line } else { self.single_line };
            let violators: Vec<NodeId> = match policy {
                BracePolicy::Always => entries.iter().copied().filter(|e| has_no_braces(t, *e)).collect(),
                BracePolicy::Necessary => {
                    entries.iter().copied().filter(|e| !is_multi_statement(t, *e) && has_unnecessary_braces(t, *e)).collect()
                }
                BracePolicy::Never => entries.iter().copied().filter(|e| has_unnecessary_braces(t, *e)).collect(),
                BracePolicy::Consistent => {
                    let braces = entries.iter().filter(|e| has_unnecessary_braces(t, **e)).count();
                    let no_braces = entries.iter().filter(|e| has_no_braces(t, **e)).count();
                    if braces != 0 && no_braces != 0 { entries.first().copied().into_iter().collect() } else { Vec::new() }
                }
            };
            for violator in violators {
                let reported = match policy {
                    BracePolicy::Consistent => t.first_child_of_kind(when, WHEN_KEYWORD),
                    _ => t.first_child_of_kind(violator, ARROW),
                };
                let Some(reported) = reported else { continue };
                let message = match policy {
                    BracePolicy::Always => "Missing braces on this branch, add them.",
                    BracePolicy::Consistent => "Inconsistent braces, make sure all branches either have or don't have braces.",
                    BracePolicy::Necessary | BracePolicy::Never => "Extra braces exist on this branch, remove them.",
                };
                let n = t.node(reported);
                let (element, start, end) = (t.parent(reported).unwrap_or(when), n.start, n.end);
                ctx.report_range(element, start, end, message);
            }
        }
    }
}

/// `KtWhenEntry.expression` (the branch body).
fn entry_expression(t: &SyntaxTree, entry: NodeId) -> Option<NodeId> {
    t.first_expression_child(entry)
}

fn has_no_braces(t: &SyntaxTree, entry: NodeId) -> bool {
    entry_expression(t, entry).is_none_or(|e| t.kind(e) != BLOCK)
}

/// Braces around a non-empty body that are not needed to disambiguate a single lambda.
fn has_unnecessary_braces(t: &SyntaxTree, entry: NodeId) -> bool {
    let Some(block) = entry_expression(t, entry).filter(|e| t.kind(*e) == BLOCK) else { return false };
    match t.block_statements(block)[..] {
        [] => false,
        [single] if t.kind(single) == LAMBDA_EXPRESSION => {
            t.function_literal(single).is_some_and(|f| t.first_child_of_kind(f, ARROW).is_some())
        }
        _ => true,
    }
}

fn is_multi_statement(t: &SyntaxTree, entry: NodeId) -> bool {
    entry_expression(t, entry).is_some_and(|e| t.kind(e) == BLOCK && t.block_statements(e).len() > 1)
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/BracesOnWhenStatementsSpec.kt
// (the dynamic test factories are expanded to one `test_combinations` call per `flag`).
#[cfg(test)]
mod tests {
    use crate::rules::detekt::style::util_part3::tests::{occurrence, test_brace_combinations};

    fn test_combinations(single_line: &str, multi_line: &str, code: &str, locations: &[(&str, usize)]) {
        test_brace_combinations(super::provider, single_line, multi_line, code, locations);
    }

    #[test]
    fn validate_behavior_of_occurrence_function() {
        let code = "fun f() { if (true) else if (true) if (true) true }";
        assert_eq!(occurrence(code, "if", 1), (10, 12));
        assert_eq!(occurrence(code, "if", 2), (25, 27));
        assert_eq!(occurrence(code, "if", 3), (35, 37));
        assert_eq!(occurrence(code, "else", 1), (20, 24));
    }

    #[test]
    fn special_test_cases_special_when_conditions() {
        test_combinations("never", "always", r#"                    fun main() {
                        when (0) {
    1, 2 -> { println() }
    in 3..4 -> { println() }
    is Int -> { println() }
    5, 6, in 7..8, is Number -> { println() }
    else -> { println() }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 3), ("->", 4), ("->", 5)]);
    }

    #[test]
    fn special_test_cases_extra_line_break_between_branches() {
        test_combinations("never", "always", r#"                    fun main() {
                        when (1) {

    1 -> println()

    2 -> println()

    else -> println()

}
                    }"#, &[]);
    }

    #[test]
    fn special_test_cases_nested_when_inside_when_case_block() {
        test_combinations("never", "always", r#"                    fun main() {
                        when (1) {
    1 -> { 
        when (2) { 1 -> println(); else -> { println() } }
    }
    2 -> println()
    else -> { println() }
}
                    }"#, &[("->", 3), ("->", 4)]);
    }

    #[test]
    fn special_test_cases_nested_when_inside_when_subject() {
        test_combinations("never", "always", r#"                    fun main() {
                        when (when (2) { 1 -> { 1 }; else -> { 2 } }) {
    1 -> {
        println()
    }
    2 -> println()
    else -> { println() }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 4)]);
    }

    #[test]
    fn special_test_cases_nested_when_inside_when_condition() {
        test_combinations("never", "always", r#"                    fun main() {
                        fun f(s: String?) {
    when {
        when { s != null -> { s.length }; else -> { 0 } } > 5 -> {
            true
        }
        when(s) { "foo" -> { 1 }; "bar" -> { 1 }; else -> { 2 } } == 1 -> false
        else -> { null }
    }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 4), ("->", 5), ("->", 6), ("->", 7)]);
    }

    #[test]
    fn special_test_cases_weird_curly_formatting_for_multiline_whens() {
        test_combinations("never", "always", r#"                    fun main() {
                        when (1) {
    1 -> 
    {
        println()
    }
    2 -> { println()
    }
    3 -> { 
    println() }
    else -> 
        { println() }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_always_missing_braces_are_flagged() {
        test_combinations("always", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> { println(); println() }
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn single_line_always_existing_braces_are_accepted() {
        test_combinations("always", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> { println() }
    else -> { println(); println() }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_always_partially_missing_braces_are_flagged_first_branch() {
        test_combinations("always", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> { println() }
    else -> { println(); println() }
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn single_line_always_partially_missing_braces_are_flagged_last_branch() {
        test_combinations("always", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> { println(); println() }
    else -> println()
}
                    }"#, &[("->", 3)]);
    }

    #[test]
    fn single_line_always_partially_missing_braces_are_flagged_middle_branches() {
        test_combinations("always", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println(); println() }
    2 -> println()
    else -> { println() }
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn single_line_never_no_braces_are_accepted() {
        test_combinations("never", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> println()
    else -> println()
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_never_existing_braces_are_flagged() {
        test_combinations("never", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> { println() }
    else -> { println(); println() }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 3)]);
    }

    #[test]
    fn single_line_never_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("never", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println(); println() }
    2 -> println()
    else -> println()
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn single_line_never_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("never", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> println()
    else -> { println() }
}
                    }"#, &[("->", 3)]);
    }

    #[test]
    fn single_line_never_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("never", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> { println() }
    else -> println()
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn single_line_never_empty_blocks_are_accepted() {
        test_combinations("never", "*", r#"                    fun main() {
                        fun test(i: Int) {
    when {
        i == 1 -> println(1)
        i == 2 -> {}
        i == 3 -> {}
        else -> println(4)
    }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_never_necessary_braces_for_lambda_expression_are_accepted() {
        test_combinations("never", "*", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { { 1 } }
        else -> { { 2 } }
    }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_never_unnecessary_braces_for_lambda_expression_are_flagged() {
        test_combinations("never", "*", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { { -> 1 } }
        else -> { { -> 2 } }
    }
}
                    }"#, &[("->", 2), ("->", 4)]);
    }

    #[test]
    fn single_line_necessary_no_braces_are_accepted() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> println()
    else -> { println(); println() }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_necessary_existing_braces_are_flagged() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> { println() }
    else -> { println() }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 3)]);
    }

    #[test]
    fn single_line_necessary_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> println()
    else -> { println(); println() }
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn single_line_necessary_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println(); println() }
    2 -> println()
    else -> { println() }
}
                    }"#, &[("->", 3)]);
    }

    #[test]
    fn single_line_necessary_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> { println() }
    else -> { println(); println() }
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn single_line_necessary_empty_blocks_are_accepted() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        fun test(i: Int) {
    when {
        i == 1 -> println(1)
        i == 2 -> {}
        i == 3 -> {}
        else -> println(4)
    }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_necessary_necessary_braces_for_lambda_expression_are_accepted() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { { 1 } }
        else -> { { 2 } }
    }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_necessary_unnecessary_braces_for_lambda_expression_are_flagged() {
        test_combinations("necessary", "*", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { { -> 1 } }
        else -> { { -> 2 } }
    }
}
                    }"#, &[("->", 2), ("->", 4)]);
    }

    #[test]
    fn single_line_consistent_no_braces_are_accepted() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> println()
    else -> println()
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_consistent_existing_braces_are_accepted() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> { println() }
    else -> { println() }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_consistent_partial_braces_are_flagged_first_branch() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        when (1) {
    1 -> println()
    2 -> { println() }
    else -> { println() }
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn single_line_consistent_partial_braces_are_flagged_last_branch() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> { println() }
    else -> println()
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn single_line_consistent_partial_braces_are_flagged_middle_branches() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        when (1) {
    1 -> { println() }
    2 -> println()
    else -> { println() }
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn single_line_consistent_empty_blocks_are_accepted() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        fun test(i: Int) {
    when {
        i == 1 -> println(1)
        i == 2 -> {}
        i == 3 -> {}
        else -> println(4)
    }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_consistent_necessary_braces_for_lambda_expression_are_accepted() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { { 1 } }
        else -> { -> 2 }
    }
}
                    }"#, &[]);
    }

    #[test]
    fn single_line_consistent_unnecessary_braces_for_lambda_expression_are_flagged() {
        test_combinations("consistent", "*", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { -> 1 }
        else -> { { -> 2 } }
    }
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn multi_line_always_missing_braces_are_flagged() {
        test_combinations("*", "always", r#"                    fun main() {
                        when (1) {
    1 -> 
        println()
    2 -> { println() }
    else -> {
        println()
        println()
    }
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn multi_line_always_existing_braces_are_accepted() {
        test_combinations("*", "always", r#"                    fun main() {
                        when (1) {
    1 -> { 
        println()
    }
    2 -> { println() }
    else -> {
        println()
        println()
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_always_partially_missing_braces_are_flagged_first_branch() {
        test_combinations("*", "always", r#"                    fun main() {
                        when (1) {
    1 -> { 
        println()
    }
    2 -> println()
    else -> {
        println()
        println()
    }
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn multi_line_always_partially_missing_braces_are_flagged_last_branch() {
        test_combinations("*", "always", r#"                    fun main() {
                        when (1) {
    1 -> { 
        println()
    }
    2 -> {
        println()
        println()
    }
    else -> 
        println()
}
                    }"#, &[("->", 3)]);
    }

    #[test]
    fn multi_line_always_partially_missing_braces_are_flagged_middle_branches() {
        test_combinations("*", "always", r#"                    fun main() {
                        when (1) {
    1 -> { 
        println()
    }
    2 ->
        println()
    else -> { 
        println()
        println()
    }
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn multi_line_never_no_braces_are_accepted() {
        test_combinations("*", "never", r#"                    fun main() {
                        when (1) {
    1 ->
        println()
    2 ->
        println()
    else ->
        println()
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_never_existing_braces_are_flagged() {
        test_combinations("*", "never", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 -> {
        println()
    }
    else -> {
        println()
    }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 3)]);
    }

    #[test]
    fn multi_line_never_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("*", "never", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 ->
        println()
    
    else ->
        println()
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn multi_line_never_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("*", "never", r#"                    fun main() {
                        when (1) {
    1 ->
        println()
    2 ->
        println()
    else -> {
        println()
        println()
    }
}
                    }"#, &[("->", 3)]);
    }

    #[test]
    fn multi_line_never_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("*", "never", r#"                    fun main() {
                        when (1) {
    1 ->
        println()
    
    2 -> {
        println()
        println()
    }
    
    else ->
        println()
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn multi_line_never_empty_blocks_are_accepted() {
        test_combinations("*", "never", r#"                    fun main() {
                        fun test(i: Int) {
    when {
        i == 1 -> 
            println(1)
        i == 2 -> {
        }
        i == 3 -> {
        }
        else ->
            println(4)
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_never_necessary_braces_for_lambda_expression_are_accepted() {
        test_combinations("*", "never", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> {
            { 1 }
        }
        else -> {
            { 2 }
        }
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_never_unnecessary_braces_for_lambda_expression_are_flagged() {
        test_combinations("*", "never", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> {
            { -> 1 }
        }
        else -> {
            { -> 2 }
        }
    }
}
                    }"#, &[("->", 2), ("->", 4)]);
    }

    #[test]
    fn multi_line_necessary_no_braces_are_accepted() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        when (1) {
    1 ->
        println()
    2 ->
        println()
    else ->
        println()
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_necessary_existing_braces_are_flagged() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 -> {
        println()
    }
    else -> {
        println()
    }
}
                    }"#, &[("->", 1), ("->", 2), ("->", 3)]);
    }

    #[test]
    fn multi_line_necessary_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 -> {
        println()
        println()
    }
    else -> {
        println()
        println()
    }
}
                    }"#, &[("->", 1)]);
    }

    #[test]
    fn multi_line_necessary_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
        println()
    }
    2 -> {
        println()
        println()
    }
    else -> {
        println()
    }
}
                    }"#, &[("->", 3)]);
    }

    #[test]
    fn multi_line_necessary_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
        println()
    }
    2 -> {
        println()
    }
    else ->
        println()
    
}
                    }"#, &[("->", 2)]);
    }

    #[test]
    fn multi_line_necessary_existing_braces_are_not_flagged_when_necessary() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
        println()
    }
    2 -> {
        println()
        println()
    }
    else -> {
        println()
        println()
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_necessary_empty_blocks_are_accepted() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        fun test(i: Int) {
    when {
        i == 1 -> 
            println(1)
        i == 2 -> {
        }
        i == 3 -> {
        }
        else ->
            println(4)
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_necessary_necessary_braces_for_lambda_expression_are_accepted() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> {
            { 1 }
        }
        else -> {
            { 2 }
        }
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_necessary_unnecessary_braces_for_lambda_expression_are_flagged() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> {
            { -> 1 }
        }
        else -> {
            { -> 2 }
        }
    }
}
                    }"#, &[("->", 2), ("->", 4)]);
    }

    #[test]
    fn multi_line_consistent_no_braces_are_accepted() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        when (1) {
    1 ->
        println()
    2 ->
        println()
    else ->
        println()
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_consistent_existing_braces_are_accepted() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        when (1) {
    1 -> { 
        println()
    }
    2 -> { println() }
    else -> {
        println()
        println()
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_consistent_inconsistent_braces_are_flagged() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 -> {
        println()
    }
    else ->
        println()
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn multi_line_consistent_inconsistent_braces_are_flagged_first_branch() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 ->
        println()
    else ->
        println()
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn multi_line_consistent_inconsistent_braces_are_flagged_last_branch() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 -> {
        println()
    }
    else ->
        println()
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn multi_line_consistent_inconsistent_braces_are_flagged_middle_branches() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        when (1) {
    1 -> {
        println()
    }
    2 -> println()
    else -> {
        println()
    }
}
                    }"#, &[("when", 1)]);
    }

    #[test]
    fn multi_line_consistent_empty_blocks_are_accepted() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        fun test(i: Int) {
    when {
        i == 1 -> 
            println(1)
        i == 2 -> {
        }
        i == 3 -> {
        }
        else -> 
            println(4)
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_consistent_necessary_braces_for_lambda_expression_are_accepted() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool -> { 
            { 1 }
        }
        else ->
            { -> 2 }
    }
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_consistent_unnecessary_braces_for_lambda_expression_are_flagged() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        fun test(bool: Boolean) {
    val f: () -> Int = when {
        bool ->
            { -> 1 }
        else -> {
            { -> 2 }
        }
    }
}
                    }"#, &[("when", 1)]);
    }
}
