//! Port of detekt-metrics/src/main/kotlin/dev/detekt/metrics/CognitiveComplexity.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Kotlin implementation of the cognitive complexity metric, see the "Cognitive Complexity: A
//! new way of measuring understandability" white paper by G. Ann Campbell of SonarSource.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;

/// `CognitiveComplexity.calculate(element)`: sum of the complexity of the named functions found
/// in `element`'s subtree (the outer visitor does not descend into a function it measured).
pub fn calculate(t: &SyntaxTree, element: NodeId) -> u32 {
    let mut complexity = 0;
    let end = t.node(element).subtree_end;
    let mut i = element.0;
    while i < end {
        let id = NodeId(i);
        if t.kind(id) == FUN {
            complexity += function_complexity(t, id);
            i = t.node(id).subtree_end;
        } else {
            i += 1;
        }
    }
    complexity
}

/// `CognitiveComplexity.FunctionComplexity`: walks `function` in preorder. `nestAround { ... }`
/// is emulated with a stack of the subtree ends of the nodes whose children are nested.
fn function_complexity(t: &SyntaxTree, function: NodeId) -> u32 {
    let mut complexity = 0;
    let mut nesting_ends: Vec<u32> = Vec::new();
    // End of the subtree of the top-most binary expression being visited (`topMostBinExpr`).
    let mut top_most_bin_expr_end = 0;
    let end = t.node(function).subtree_end;
    let mut i = function.0;
    while i < end {
        while nesting_ends.last().is_some_and(|e| *e <= i) {
            nesting_ends.pop();
        }
        let nesting = nesting_ends.len() as u32;
        let id = NodeId(i);
        let subtree_end = t.node(id).subtree_end;
        let mut nest = false;
        match t.kind(id) {
            FUN if id != function => {
                if t.ancestor_of_kind(id, OBJECT_LITERAL).is_some() {
                    i = subtree_end;
                    continue;
                }
                nest = true;
            }
            WHEN | FOR | WHILE | DO_WHILE | CATCH => {
                complexity += 1 + nesting;
                nest = true;
            }
            THEN if t.parent(id).is_some_and(|p| t.kind(p) == IF) => {
                let is_else_if = t.parent(id).and_then(|p| t.parent(p)).is_some_and(|g| t.kind(g) == ELSE);
                complexity += if is_else_if { 1 } else { 1 + nesting };
                nest = true;
            }
            // `else if`: the nested if's THEN counts instead.
            ELSE if t.parent(id).is_some_and(|p| t.kind(p) == IF) && t.container_expression(id).is_none_or(|e| t.kind(e) != IF) => {
                complexity += 1;
                nest = true;
            }
            BREAK | CONTINUE | RETURN if t.first_child_of_kind(id, LABEL_QUALIFIER).is_some() => complexity += 1,
            CALL_EXPRESSION if is_recursion(t, id, function) => complexity += 1,
            LAMBDA_EXPRESSION => nest = true,
            BINARY_EXPRESSION if i >= top_most_bin_expr_end => {
                complexity += binary_expr_complexity(t, id);
                top_most_bin_expr_end = subtree_end;
            }
            _ => {}
        }
        if nest {
            nesting_ends.push(subtree_end);
        }
        i += 1;
    }
    complexity
}

/// `KtCallExpression.isRecursion()`.
fn is_recursion(t: &SyntaxTree, call: NodeId, function: NodeId) -> bool {
    // `valueArguments` of a call already include its lambda arguments, so they count twice.
    let args = t.lambda_arguments(call).len() + t.value_arguments(call).len();
    let is_inside_same_scope = match t.parent(call) {
        Some(p) if matches!(t.kind(p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) => {
            t.receiver_expression(p).is_some_and(|r| t.kind(r) == THIS_EXPRESSION)
        }
        _ => true,
    };
    let call_name = t.call_name(call);
    is_inside_same_scope && call_name.is_some() && call_name == t.name(function) && args == t.value_parameters(function).len()
}

/// `calculateBinaryExprComplexity` over all `&&`/`||` binary expressions in `top_most`'s subtree
/// (including itself), ordered by operator position.
fn binary_expr_complexity(t: &SyntaxTree, top_most: NodeId) -> u32 {
    let mut used: Vec<(u32, ktrs_syntax::SyntaxKind, bool)> = std::iter::once(top_most)
        .chain(t.descendants(top_most))
        .filter(|b| t.kind(*b) == BINARY_EXPRESSION)
        .filter_map(|b| {
            let op_ref = t.operation_reference(b)?;
            let op = t.operation_token(b).filter(|op| matches!(op, ANDAND | OROR))?;
            let is_enclosed = t.parent(b).is_some_and(|p| t.kind(p) == PARENTHESIZED);
            Some((t.node(op_ref).start, op, is_enclosed))
        })
        .collect();
    used.sort_by_key(|u| u.0);
    let mut complexity = 0;
    let mut last_op = None;
    for (_, op, is_enclosed) in used {
        if last_op != Some(op) || is_enclosed {
            complexity += 1;
        }
        last_op = Some(op);
    }
    complexity
}

// Port of detekt-metrics/src/test/kotlin/dev/detekt/metrics/CognitiveComplexitySpec.kt
#[cfg(test)]
mod tests {
    use ktrs_syntax::NodeId;

    use super::calculate;
    use crate::rules::detekt::test_util::trim_indent;

    fn complexity(code: &str) -> u32 {
        let t = ktrs_syntax::parse_file(&trim_indent(code));
        calculate(&t, NodeId::ROOT)
    }

    #[test]
    fn sums_seven_for_sum_of_primes_example() {
        let code = r#"
            fun sumOfPrimes(max: Int): Int {
                var total = 0
                next@ for (i in 1..max) {
                    for (j in 2 until i) {
                        if (i % j == 0) {
                            continue@next
                        }
                    }
                    println(i)
                    total++
                }
                return total
            }
        "#;
        assert_eq!(complexity(code), 7);
    }

    #[test]
    fn sums_one_for_get_words_example_for_a_single_when_expression() {
        let code = r#"
            fun getWords(number: Int): String = when (number) {
                1 -> "one"
                2 -> "a couple"
                3 -> "a few"
                else -> "lots"
            }
        "#;
        assert_eq!(complexity(code), 1);
    }

    #[test]
    fn recursion_adds_one_for_recursion_inside_class() {
        let code = r#"
            class A {
                fun factorial(n: Int): Int =
                    if (n >= 1) n * this.factorial(n - 1) else 1
            }
        "#;
        assert_eq!(complexity(code), 3);
    }

    #[test]
    fn recursion_adds_one_for_top_level_recursion() {
        let code = r#"
            fun factorial(n: Int): Int =
                if (n >= 1) n * factorial(n - 1) else 1
        "#;
        assert_eq!(complexity(code), 3);
    }

    #[test]
    fn recursion_does_not_add_as_it_is_only_the_same_name() {
        let code = r#"
            object O { fun factorial(i: Int): Int = i - 1 }
            fun factorial(n: Int): Int =
                if (n >= 1) n * O.factorial(n - 1) else 1
        "#;
        assert_eq!(complexity(code), 2);
    }

    #[test]
    fn ignores_shorthand_operators() {
        let code = r#"
            fun parse(args: Array<String>): Nothing = TODO()
            fun main(args: Array<String>) {
               args.takeIf { it.size > 3 }?.let(::parse) ?: error("not enough arguments")
            }
        "#;
        assert_eq!(complexity(code), 0);
    }

    #[test]
    fn adds_one_per_catch_clause() {
        let code = r#"
            fun main() {
                try {
                } catch (e: IllegalArgumentException) {
                } catch (e: IllegalStateException) {
                } catch (e: Throwable) {}
            }
        "#;
        assert_eq!(complexity(code), 3);
    }

    #[test]
    fn adds_extra_complexity_for_nesting() {
        let code = r#"
            fun main() {
                try {
                    if (true) { // +1
                        for (i in 0..10) { // +2
                            while(true) { // +3
                                // more code
                            }
                        }
                    }
                } catch (e: Exception) { // +1
                    do {} while(true) // +2
                }
            }
        "#;
        assert_eq!(complexity(code), 9);
    }

    #[test]
    fn adds_nesting_for_lambdas_but_not_complexity() {
        assert_eq!(complexity("fun main() { run { if (true) {} } }"), 2);
    }

    #[test]
    fn adds_nesting_for_nested_functions_but_not_complexity() {
        assert_eq!(complexity("fun main() { fun run() { if (true) {} } }"), 2);
    }

    #[test]
    fn does_not_count_functions_declared_inside_an_object_literal() {
        let code = r#"
            fun main() = object {
                fun run() { if (true) {} }
            }
        "#;
        assert_eq!(complexity(code), 0);
    }

    #[test]
    fn does_not_count_functions_in_an_object_literal_returned_from_a_function() {
        let code = r#"
            fun makeRunnable(): Runnable {
                return object : Runnable {
                    override fun run() { if (true) {} }
                }
            }
        "#;
        assert_eq!(complexity(code), 0);
    }

    #[test]
    fn binary_expressions_does_not_increment_on_just_a_condition() {
        assert_eq!(complexity("fun test(cond: Boolean) = !cond"), 0);
    }

    #[test]
    fn binary_expressions_adds_one_for_just_a_and() {
        assert_eq!(complexity("fun test(cond: Boolean) = !cond && !cond"), 1);
    }

    #[test]
    fn binary_expressions_adds_only_one_for_repeated_and() {
        assert_eq!(complexity("fun test(cond: Boolean) = !cond && !cond && !cond"), 1);
    }

    #[test]
    fn binary_expressions_adds_one_per_logical_alternate_operator() {
        assert_eq!(complexity("fun test(cond: Boolean) = !cond && !cond || cond"), 2);
    }

    #[test]
    fn binary_expressions_adds_one_per_logical_alternate_operator_with_like_operators_in_between() {
        let code = r#"
            fun test(cond: Boolean) {
                if (                    // +1
                    !cond
                    && !cond && !cond   // +1
                    || cond || cond     // +1
                    && cond             // +1
                ) {}
            }
        "#;
        assert_eq!(complexity(code), 4);
    }

    #[test]
    fn binary_expressions_adds_one_for_negated_but_similar_operators() {
        let code = r#"
            fun test(cond: Boolean) {
                if (                    // +1
                    !cond
                    && !(cond && cond)  // +2
                ) {}
            }
        "#;
        assert_eq!(complexity(code), 3);
    }

    #[test]
    fn binary_expressions_adds_only_one_for_a_negated_chain_of_similar_operators() {
        let code = r#"
            fun test(cond: Boolean) {
                if (                    // +1
                    !cond
                    && !(cond && cond && cond)  // +2
                ) {}
            }
        "#;
        assert_eq!(complexity(code), 3);
    }

    #[test]
    fn binary_expressions_adds_one_for_every_negated_similar_operator_chain() {
        let code = r#"
            fun test(cond: Boolean) {
                if (                            // +1
                    !cond
                    && !(cond && cond && cond)  // +2
                    || !(cond || cond)          // +2
                ) {}
            }
        "#;
        assert_eq!(complexity(code), 5);
    }

    #[test]
    fn if_else_should_count_else_as_complexity() {
        let code = r#"
            fun test(condition: Boolean) {
                if (condition) { // +1
                } else { // +1
                }
            }
        "#;
        assert_eq!(complexity(code), 2);
    }

    #[test]
    fn if_else_should_count_else_if_as_1_complexity() {
        let code = r#"
            fun test(condition: Boolean) {
                if (condition) { // +1
                } else if (condition) { // +1
                }
            }
        "#;
        assert_eq!(complexity(code), 2);
    }

    #[test]
    fn if_else_should_count_else_if_and_else_correctly() {
        let code = r#"
            fun test(condition: Boolean) {
                if (condition) { // +1
                } else if (condition) { // +1
                } else if (condition) { // +1
                } else { // + 1
                }
            }
        "#;
        assert_eq!(complexity(code), 4);
    }

    #[test]
    fn if_else_should_count_nested_else_if_correctly() {
        let code = r#"
            fun test(condition: Boolean) {
                // 18
                if (condition) { // +1
                    if (condition) { // +2
                        while(true) { // +3
                        }
                    } else if (condition) { // +1
                        while(true) { // +3
                        }
                    } else if (condition) { // +1
                        while(true) { // +3
                        }
                    } else { // +1
                        while(true) { // +3
                        }
                    }
                // 10
                } else if (condition) { // +1
                    if (condition) { // +2
                        while(true) { // +3
                        }
                    } else if (condition) // +1
                        while(true) { // +3
                        }
                // 10
                } else { // +1
                    if (condition) { // +2
                        while(true) { // +3
                        }
                    } else // +1
                        while(true) { // +3
                        }
                }
                // 1
                if (condition) { // +1
                }
            }
        "#;
        assert_eq!(complexity(code), 39);
    }
}
