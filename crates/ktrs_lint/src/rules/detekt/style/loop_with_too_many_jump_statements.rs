//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/LoopWithTooManyJumpStatements.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part2::is_loop;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str =
    "The loop contains more than one break or continue statement. The code should be refactored to increase readability.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "LoopWithTooManyJumpStatements",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(LoopWithTooManyJumpStatements { meta: meta.clone(), max_jump_count: config.int_or("maxJumpCount", 1) })
        },
    }
}

struct LoopWithTooManyJumpStatements {
    meta: RuleMeta,
    max_jump_count: i64,
}

impl Rule for LoopWithTooManyJumpStatements {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [FOR, WHILE, DO_WHILE] {
            for &l in ctx.nodes(kind) {
                let count = t.loop_body(l).map_or(0, |b| count_jumps(t, b));
                if count > self.max_jump_count {
                    let keyword_kind = match kind {
                        FOR => FOR_KEYWORD,
                        WHILE => WHILE_KEYWORD,
                        _ => DO_KEYWORD,
                    };
                    match t.first_child_of_kind(l, keyword_kind) {
                        Some(k) => {
                            let n = t.node(k);
                            ctx.report_range(l, n.start, n.end, DESCRIPTION);
                        }
                        None => ctx.report(l, DESCRIPTION),
                    }
                }
            }
        }
    }
}

/// Counts break/continue expressions in `body`, not descending into nested loops (`body` itself
/// is skipped entirely when it is a loop).
fn count_jumps(t: &SyntaxTree, body: NodeId) -> i64 {
    let mut count = 0;
    let end = t.node(body).subtree_end;
    let mut i = body.0;
    while i < end {
        let kind = t.kind(NodeId(i));
        if is_loop(kind) {
            i = t.node(NodeId(i)).subtree_end;
            continue;
        }
        if matches!(kind, BREAK | CONTINUE) {
            count += 1;
        }
        i += 1;
    }
    count
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/LoopWithTooManyJumpStatementsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, text_locations, trim_indent};

    const FOR_CODE: &str = r#"
        fun f(i: Int) {
            for (j in 1..2) {
                if (i > 1) {
                    break
                } else {
                    continue
                }
            }
        }
    "#;
    const WHILE_CODE: &str = r#"
        fun f(i: Int) {
            while (i < 3) {
                if (i > 1) break else continue
            }
        }
    "#;
    const DO_CODE: &str = r#"
        fun f(i: Int) {
            do {
                if (i > 2) break else continue
            } while (i < 1)
        }
    "#;

    #[test]
    fn reports_for_loops_with_more_than_1_break_or_continue_statement() {
        assert_eq!(text_locations(&lint(super::provider(), &trim_indent(FOR_CODE))), vec![(20, 23)]);
    }

    #[test]
    fn reports_while_loops_with_more_than_1_break_or_continue_statement() {
        assert_eq!(text_locations(&lint(super::provider(), &trim_indent(WHILE_CODE))), vec![(20, 25)]);
    }

    #[test]
    fn reports_do_loops_with_more_than_1_break_or_continue_statement() {
        assert_eq!(text_locations(&lint(super::provider(), &trim_indent(DO_CODE))), vec![(20, 22)]);
    }

    #[test]
    fn does_not_report_for_loops_when_max_count_configuration_is_set_to_2() {
        assert!(lint_with(super::provider(), "maxJumpCount: 2", &trim_indent(FOR_CODE)).is_empty());
    }

    #[test]
    fn does_not_report_while_loops_when_max_count_configuration_is_set_to_2() {
        assert!(lint_with(super::provider(), "maxJumpCount: 2", &trim_indent(WHILE_CODE)).is_empty());
    }

    #[test]
    fn does_not_report_do_loops_when_max_count_configuration_is_set_to_2() {
        assert!(lint_with(super::provider(), "maxJumpCount: 2", &trim_indent(DO_CODE)).is_empty());
    }

    #[test]
    fn does_not_report_for_loop_with_less_than_1_break_statement() {
        let code = trim_indent(
            r#"
            fun onlyOneJump() {
                for (i in 1..2) {
                    if (i > 1) break
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_nested_loop_with_less_than_1_break_or_continue_statement() {
        let code = trim_indent(
            r#"
            fun jumpsInNestedLoops() {
                for (i in 1..10) {
                    if (i > 5) break
                    // jump statements of the inner loop must not be counted in the outer loop
                    while (i < 3) {
                        if (i > 1) continue
                    }
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
