//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/optional/MandatoryBracesLoops.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part3::spans_multiple_code_lines;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "A multi-line loop was found that does not have braces. These should be added to improve readability.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MandatoryBracesLoops",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(MandatoryBracesLoops { meta: meta.clone() }),
    }
}

struct MandatoryBracesLoops {
    meta: RuleMeta,
}

impl Rule for MandatoryBracesLoops {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [FOR, WHILE] {
            for &loop_ in ctx.nodes(kind) {
                let body = t.loop_body(loop_);
                if is_block(t, body) {
                    continue;
                }
                // A whitespace sibling after `)` containing a line break.
                let has_no_braces = t.first_child_of_kind(loop_, RPAR).is_some_and(|rpar| {
                    std::iter::successors(t.next_sibling(rpar), |s| t.next_sibling(*s))
                        .any(|s| t.kind(s) == WHITE_SPACE && t.node_text(s).contains('\n'))
                });
                if has_no_braces {
                    ctx.report(body.unwrap_or(loop_), DESCRIPTION);
                }
            }
        }
        for &loop_ in ctx.nodes(DO_WHILE) {
            let body = t.loop_body(loop_);
            if is_block(t, body) || !spans_multiple_code_lines(t, loop_) {
                continue;
            }
            // detekt inspects the siblings following the do-while expression itself (its
            // `whileKeyword` is a child, so the `takeWhile` never stops early).
            let has_no_braces = std::iter::successors(t.next_sibling(loop_), |s| t.next_sibling(*s))
                .any(|s| t.kind(s) == WHITE_SPACE && t.node_text(s).contains('\n'));
            if has_no_braces {
                ctx.report(body.unwrap_or(loop_), DESCRIPTION);
            }
        }
    }
}

fn is_block(t: &SyntaxTree, body: Option<NodeId>) -> bool {
    body.is_some_and(|b| t.kind(b) == BLOCK)
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/optional/MandatoryBracesLoopsSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint, reported_texts, starts, text_locations, trim_indent};

    fn check(code: &str) -> (String, Vec<Issue>) {
        let code = trim_indent(code);
        let findings = lint(super::provider(), &code);
        (code, findings)
    }

    #[test]
    fn for_does_not_report_with_braces() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10) {
                    println(i)
                }
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn for_does_not_report_full_loop_on_single_line() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10) println(i)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn for_does_not_report_full_loop_on_single_line_with_multiple_statements() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10) println(i); print(' ')
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn for_reports_multi_line_without_braces() {
        let (code, f) = check(
            r#"
            fun test() {
                for (i in 0..10)
                    println(i)
            }
            "#,
        );
        assert_eq!(reported_texts(&f, &code), ["println(i)"]);
    }

    #[test]
    fn for_does_not_report_on_suppression() {
        let (_, f) = check(
            r#"
            fun test() {
                @Suppress("MandatoryBracesLoops")
                for (i in 0..10)
                    println(i)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn for_does_not_report_nested_loops_with_braces() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10) {
                    for (j in 0..10) {
                        println()
                    }
                }
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn for_does_not_report_nested_loops_on_single_line() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10) for (j in 0..10) println()
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn for_reports_in_nested_loop_outer() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10)
                    for (j in 0..10) {
                        println()
                    }
            }
            "#,
        );
        assert_eq!(starts(&f), [(3, 9)]);
    }

    #[test]
    fn for_reports_in_nested_loop_inner() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10) {
                    for (j in 0..10)
                        println()
                }
            }
            "#,
        );
        assert_eq!(f.len(), 1);
    }

    #[test]
    fn for_reports_both_violations_in_nested_loop() {
        let (_, f) = check(
            r#"
            fun test() {
                for (i in 0..10)
                    for (j in 0..10)
                        println()
            }
            "#,
        );
        assert_eq!(text_locations(&f), [(42, 80), (71, 80)]);
    }

    #[test]
    fn for_reports_with_multi_line_if_statement() {
        let (_, f) = check(
            r#"
            fun test() {
                // because if statements are expressions, this code properly prints "Odd" and "Even"
                for (i in 0..10)
                    if (i % 2 == 0) {
                        println("Even")
                    } else {
                        println("Odd")
                    }
            }
            "#,
        );
        assert_eq!(starts(&f), [(4, 9)]);
    }

    #[test]
    fn for_reports_inside_of_if_statement_without_braces() {
        let (_, f) = check(
            r#"
            fun test() {
                // this if statement would also be reported, but we're only checking the loop
                val i = 2
                if (i % 2 == 0)
                    for (j in 0..10)
                        println(i)
                else {
                    println("Odd")
                }
            }
            "#,
        );
        assert_eq!(starts(&f), [(6, 13)]);
    }

    #[test]
    fn while_does_not_report_with_braces() {
        let (_, f) = check(
            r#"
            fun test() {
                while(true) {
                    println()
                }
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn while_does_not_report_full_loop_on_single_line() {
        let (_, f) = check(
            r#"
            fun test() {
                while(true) println()
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn while_reports_multi_line_without_braces() {
        let (code, f) = check(
            r#"
            fun test() {
                while (true)
                    println()
            }
            "#,
        );
        assert_eq!(reported_texts(&f, &code), ["println()"]);
    }

    #[test]
    fn while_does_not_report_on_suppression() {
        let (_, f) = check(
            r#"
            fun test() {
                @Suppress("MandatoryBracesLoops")
                while(true)
                    println()
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn while_reports_in_nested_loop_inner() {
        let (_, f) = check(
            r#"
            fun test() {
                while (true) {
                    while (true)
                        println()
                }
            }
            "#,
        );
        assert_eq!(f.len(), 1);
    }

    #[test]
    fn do_while_does_not_report_with_braces() {
        let (_, f) = check(
            r#"
            fun test() {
                do {
                    println()
                } while(true)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn do_while_does_not_report_full_loop_on_single_line() {
        let (_, f) = check(
            r#"
            fun test() {
                do println() while(true)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn do_while_reports_multi_line_without_braces() {
        let (code, f) = check(
            r#"
            fun test() {
                do
                    println()
                while (true)
            }
            "#,
        );
        assert_eq!(reported_texts(&f, &code), ["println()"]);
    }

    #[test]
    fn do_while_does_not_report_on_suppression() {
        let (_, f) = check(
            r#"
            fun test() {
                @Suppress("MandatoryBracesLoops")
                do
                    println()
                while(true)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn do_while_does_not_report_nested_loops_with_braces() {
        let (_, f) = check(
            r#"
            fun test() {
                do {
                    while (true) {
                        println()
                    }
                } while (true)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn do_while_does_not_report_nested_loops_on_single_line() {
        let (_, f) = check(
            r#"
            fun test() {
                var i = 0
                do do i += 1 while(i < 5) while (i < 5)
            }
            "#,
        );
        assert!(f.is_empty());
    }

    #[test]
    fn do_while_reports_in_nested_loop_outer() {
        let (_, f) = check(
            r#"
            fun test() {
                do
                    do {
                        println()
                    } while (true)
                while (true)
            }
            "#,
        );
        assert_eq!(starts(&f), [(3, 9)]);
    }

    #[test]
    fn do_while_reports_in_nested_loop_inner() {
        let (_, f) = check(
            r#"
            fun test() {
                do {
                    do
                        println()
                    while(true)
                } while (true)
            }
            "#,
        );
        assert_eq!(f.len(), 1);
    }
}
