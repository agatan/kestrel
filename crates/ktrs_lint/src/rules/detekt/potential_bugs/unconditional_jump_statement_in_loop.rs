//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnconditionalJumpStatementInLoop.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnconditionalJumpStatementInLoop",
            rule_set: "potential-bugs",
            description: "An unconditional jump statement in a loop is useless. The loop itself is only executed once.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnconditionalJumpStatementInLoop { meta: meta.clone() }),
    }
}

struct UnconditionalJumpStatementInLoop {
    meta: RuleMeta,
}

/// `isJumpStatement()`: a break, a continue, or a return that is neither `return x ?: break`
/// / `return x ?: continue` nor preceded by a sibling containing a jump statement.
fn is_jump_statement(t: &SyntaxTree, e: NodeId) -> bool {
    match t.kind(e) {
        BREAK | CONTINUE => true,
        RETURN => !is_followed_by_elvis_jump(t, e) && !is_after_conditional_jump_statement(t, e),
        _ => false,
    }
}

fn is_followed_by_elvis_jump(t: &SyntaxTree, ret: NodeId) -> bool {
    t.returned_expression(ret).is_some_and(|r| {
        t.kind(r) == BINARY_EXPRESSION
            && t.operation_token(r) == Some(ELVIS)
            && t.binary_right(r).is_some_and(|right| matches!(t.kind(right), BREAK | CONTINUE))
    })
}

/// `siblings(forward = false, withItself = false).any { it.anyDescendantOfType { isJumpStatement } }`
/// (siblings include tokens, which never contain jumps).
fn is_after_conditional_jump_statement(t: &SyntaxTree, e: NodeId) -> bool {
    std::iter::successors(t.prev_sibling(e), |s| t.prev_sibling(*s))
        .any(|s| is_jump_statement(t, s) || t.descendants(s).any(|d| is_jump_statement(t, d)))
}

fn has_jump_statements(t: &SyntaxTree, loop_: NodeId, label: Option<&str>) -> bool {
    let Some(body) = t.loop_body(loop_) else { return false };
    if t.kind(body) != BLOCK {
        return is_jump_statement(t, body);
    }
    // `body.children`: PSI `getChildren()` skips tokens and comments.
    t.children(body)
        .filter(|c| !t.kind(*c).is_token())
        .take_while(|&c| {
            let Some(label) = label else { return true };
            // The first continue (preorder, including `c` itself) must not target this loop.
            let first_continue = std::iter::once(c).chain(t.descendants(c)).find(|d| t.kind(*d) == CONTINUE);
            first_continue.is_none_or(|cont| t.target_label(cont) != Some(label))
        })
        .any(|c| is_jump_statement(t, c))
}

impl Rule for UnconditionalJumpStatementInLoop {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [FOR, WHILE, DO_WHILE] {
            for &loop_ in ctx.nodes(kind) {
                let label = t.parent(loop_).filter(|p| t.kind(*p) == LABELED_EXPRESSION).and_then(|p| t.target_label(p));
                if has_jump_statements(t, loop_, label) {
                    ctx.report(
                        loop_,
                        "This loop contains an unconditional jump expression which essentially renders it useless as it will \
                        exit the loop during the first iteration.",
                    );
                }
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnconditionalJumpStatementInLoopSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_an_unconditional_return_in_for_loop() {
        assert_eq!(findings("fun f() {\n    for (i in 1..2) return\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_return_in_while_loop() {
        assert_eq!(findings("fun f() {\n    while (true) { return }\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_return_in_do_while_loop() {
        assert_eq!(findings("fun f() {\n    do { return } while(true)\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_continue_in_for_loop() {
        assert_eq!(findings("fun f() {\n    for (i in 1..2) continue\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_continue_in_while_loop() {
        assert_eq!(findings("fun f() {\n    while (true) { continue }\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_continue_in_do_while_loop() {
        assert_eq!(findings("fun f() {\n    do { continue } while(true)\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_break_in_for_loop() {
        assert_eq!(findings("fun f() {\n    for (i in 1..2) break\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_break_in_while_loop() {
        assert_eq!(findings("fun f() {\n    while (true) { break }\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_break_in_do_while_loop() {
        assert_eq!(findings("fun f() {\n    do { break } while(true)\n}"), 1);
    }

    #[test]
    fn reports_an_unconditional_return_in_a_nested_loop() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    for (j in 1..2) {
                        return
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_an_unconditional_continue_in_a_nested_loop() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    for (j in 1..2) {
                        continue
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn reports_an_unconditional_break_in_a_nested_loop() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    for (j in 1..2) {
                        break
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_not_report_a_conditional_return_in_an_if_else_block() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    if (i > 1) {
                        return
                    }
                    if (i > 1) println() else return
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_continue_in_an_if_else_block() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    if (i > 1) {
                        continue
                    }
                    if (i > 1) println() else continue
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_break_in_an_if_else_block() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    if (i > 1) {
                        break
                    }
                    if (i > 1) println() else break
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn reports_an_unconditional_return_after_elvis_operator() {
        let code = r#"
            fun main() {
                fun compute(i: Int) = null
                for (i in 1..5)
                    return compute(i) ?: return
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_not_report_a_conditional_continue_after_elvis_operator() {
        let code = r#"
            fun f(): Int {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    return compute(i) ?: continue
                }
                return 0
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_break_after_elvis_operator() {
        let code = r#"
            fun f(): Int {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    return compute(i) ?: break
                }
                return 0
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_return_after_assignment_with_elvis_operator() {
        let code = r#"
            fun f(): Int {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    val int = compute(i) ?: return 0
                    return int + 1
                }
                return 0
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_continue_after_assignment_with_elvis_operator() {
        let code = r#"
            fun f(): Int {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    val int = compute(i) ?: continue
                    return int + 1
                }
                return 0
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_break_after_assignment_with_elvis_operator() {
        let code = r#"
            fun f(): Int {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    val int = compute(i) ?: break
                    return int + 1
                }
                return 0
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_return_after_expression_with_elvis_operator() {
        let code = r#"
            fun f() {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    compute(i) ?: return
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_continue_after_expression_with_elvis_operator() {
        let code = r#"
            fun f() {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    compute(i) ?: continue
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_break_after_expression_with_elvis_operator() {
        let code = r#"
            fun f() {
                fun compute(i: Int): Int? = null
                for (i in 1..5) {
                    compute(i) ?: break
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_jump_in_a_nested_block() {
        let code = r#"
            fun f() {
                for (i in 1..2) {
                    try {
                        break
                    } finally {
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_return_after_a_conditional_jump() {
        let code = r#"
                fun f(): Int {
                    for (i in 0 until 10) {
                        val a = i * i
                        if (a < 27) continue
                        return a
                    }
                    return 0
                }

                fun g(): Int {
                    for (i in 0 until 10) {
                        val a = i * i
                        when {
                            a < 27 -> continue
                        }
                        return a
                    }
                    return 0
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_conditional_break_in_a_single_body_expression() {
        let code = r#"
            import java.util.concurrent.BlockingQueue

            fun <T> BlockingQueue<T>.pollEach(action: (T) -> Unit) {
                while (true) this.poll()?.let { action(it) } ?: break
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_break_in_while_when_break_execution_depends_on_previous_expression() {
        let code = r#"
            fun main() {
                val lastIndex = 3
                val cycles = intArrayOf(1, 2, 3, 4)
                outer@ while (true) {
                    for (i in lastIndex downTo 0) {
                        if (cycles[i] != 0) {
                            continue@outer
                        }
                        println(cycles[i])
                    }
                    break
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_a_break_in_while_when_break_execution_depends_on_previous_to_previous_expression() {
        let code = r#"
            fun main() {
                val lastIndex = 3
                val cycles = intArrayOf(1, 2, 3, 4)
                outer@ while (true) {
                    for (i in lastIndex downTo 0) {
                        if (cycles[i] != 0) {
                            continue@outer
                        }
                        println(cycles[i])
                    }
                    println("test")
                    break
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_report_a_break_in_while_when_break_and_previous_expression_doesnt_use_labels() {
        let code = r#"
            fun main() {
                val lastIndex = 3
                val cycles = intArrayOf(1, 2, 3, 4)
                outer@ while (true) {
                    for (i in lastIndex downTo 0) {
                        if (cycles[i] != 0) {
                            println("not zero")
                        }
                        println(cycles[i])
                    }
                    break
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_report_a_break_in_while_when_previous_statement_continue_refer_to_different_label() {
        let code = r#"
            fun main() {
                val lastIndex = 3
                val cycles = intArrayOf(1, 2, 3, 4)
                outer@ while (true) {
                    break
                    for (i in lastIndex downTo 0) {
                        if (cycles[i] != 0) {
                            continue@outer
                        }
                        println(cycles[i])
                    }
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_report_a_break_in_while_when_break_is_before_the_rest_of_the_statements() {
        let code = r#"
            fun main() {
                val lastIndex = 3
                val cycles = intArrayOf(1, 2, 3, 4)
                outer@ while (true) {
                    inner@ for (i in lastIndex downTo 0) {
                        if (cycles[i] != 0) {
                            continue@inner
                        }
                        println(cycles[i])
                    }
                    break
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }
}
