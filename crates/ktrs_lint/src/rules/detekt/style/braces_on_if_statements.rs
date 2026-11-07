//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/BracesOnIfStatements.kt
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
            id: "BracesOnIfStatements",
            rule_set: "style",
            description: "Braces do not comply with the specified policy",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(BracesOnIfStatements {
                meta: meta.clone(),
                single_line: BracePolicy::from_config(meta, config, "singleLine", "never"),
                multi_line: BracePolicy::from_config(meta, config, "multiLine", "always"),
            })
        },
    }
}

struct BracesOnIfStatements {
    meta: RuleMeta,
    single_line: BracePolicy,
    multi_line: BracePolicy,
}

impl Rule for BracesOnIfStatements {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &if_ in ctx.nodes(IF) {
            // `else` branches are handled by the visit of the initial `if` of the chain.
            let parent_if = t.parent(if_).filter(|p| t.kind(*p) == ELSE).and_then(|p| t.parent(p));
            if parent_if.is_some_and(|p| t.kind(p) == IF && t.if_else(p) == Some(if_)) {
                continue;
            }
            let policy = if t.node_text(if_).contains('\n') { self.multi_line } else { self.single_line };
            let branches = walk(t, if_);
            let violators: Vec<NodeId> = match policy {
                BracePolicy::Always => branches.iter().copied().filter(|b| !has_braces(t, *b)).collect(),
                BracePolicy::Necessary => {
                    branches.iter().copied().filter(|b| !is_multi_statement(t, *b) && has_braces(t, *b)).collect()
                }
                BracePolicy::Never => branches.iter().copied().filter(|b| has_braces(t, *b)).collect(),
                BracePolicy::Consistent => {
                    let braces = branches.iter().filter(|b| has_braces(t, **b)).count();
                    if braces != 0 && braces != branches.len() { branches.first().copied().into_iter().collect() } else { Vec::new() }
                }
            };
            for violator in violators {
                report(ctx, violator, policy);
            }
        }
    }
}

/// The `then`/`else` branches of an `if`-`else if`-`else` chain.
fn walk(t: &SyntaxTree, if_: NodeId) -> Vec<NodeId> {
    let mut list = Vec::new();
    let mut current = Some(if_);
    while let Some(c) = current.filter(|c| t.kind(*c) == IF) {
        list.extend(t.if_then(c));
        let else_ = t.if_else(c);
        // `else if` is part of the chain; qualified/binary expressions chain the `if` with
        // something else.
        list.extend(else_.filter(|e| {
            !matches!(t.kind(*e), IF | DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | BINARY_EXPRESSION)
        }));
        current = else_;
    }
    list
}

fn has_braces(t: &SyntaxTree, branch: NodeId) -> bool {
    t.kind(branch) == BLOCK
}

fn is_multi_statement(t: &SyntaxTree, branch: NodeId) -> bool {
    t.kind(branch) == BLOCK && t.block_statements(branch).len() > 1
}

fn report(ctx: &mut FileContext<'_>, violator: NodeId, policy: BracePolicy) {
    let t = ctx.tree;
    // violator.parent (THEN/ELSE container).parent is the `if`.
    let Some(container) = t.parent(violator) else { return };
    let Some(if_) = t.parent(container) else { return };
    let keyword = if t.kind(container) == THEN { IF_KEYWORD } else { ELSE_KEYWORD };
    let message = match policy {
        BracePolicy::Always => "Missing braces on this branch, add them.",
        BracePolicy::Consistent => "Inconsistent braces, make sure all branches either have or don't have braces.",
        BracePolicy::Necessary => "Extra braces exist on this branch, remove them (ignore multi-statement).",
        BracePolicy::Never => "Extra braces exist on this branch, remove them.",
    };
    match t.first_child_of_kind(if_, keyword) {
        Some(k) => {
            let n = t.node(k);
            let (start, end) = (n.start, n.end);
            ctx.report_range(if_, start, end, message);
        }
        None => ctx.report(violator, message),
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/BracesOnIfStatementsSpec.kt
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
    #[should_panic(expected = "There's no 4. occurrence")]
    fn validate_behavior_of_occurrence_function_missing() {
        occurrence("fun f() { if (true) else if (true) if (true) true }", "if", 4);
    }

    #[test]
    fn single_line_always_missing_braces_are_flagged() {
        test_combinations("always", "*", r#"fun main() {
    if (true) println()
}"#, &[("if", 1)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else println()
}"#, &[("if", 1), ("else", 1)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println()
}"#, &[("if", 1), ("if", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println() else println()
}"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println()
}"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else println()
}"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn single_line_always_existing_braces_are_accepted() {
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() }
}"#, &[]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else { println() }
}"#, &[]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() }
}"#, &[]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else { println() }
}"#, &[]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() }
}"#, &[]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() } else { println() }
}"#, &[]);
    }

    #[test]
    fn single_line_always_partially_missing_braces_are_flagged_first_branch() {
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else println()
}"#, &[("else", 1)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) println()
}"#, &[("if", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else println()
}"#, &[("if", 2), ("else", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println()
}"#, &[("if", 2), ("if", 3)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println() else println()
}"#, &[("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn single_line_always_partially_missing_braces_are_flagged_last_branch() {
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else { println() }
}"#, &[("if", 1)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println() else { println() }
}"#, &[("if", 1), ("if", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) { println() }
}"#, &[("if", 1), ("if", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3)]);
    }

    #[test]
    fn single_line_always_partially_missing_braces_are_flagged_middle_branches() {
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else println()
}"#, &[("if", 1), ("else", 2)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) println()
}"#, &[("if", 1), ("if", 3)]);
        test_combinations("always", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) { println() } else println()
}"#, &[("if", 1), ("else", 3)]);
    }

    #[test]
    fn single_line_never_no_braces_are_accepted() {
        test_combinations("never", "*", r#"fun main() {
    if (true) println()
}"#, &[]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else println()
}"#, &[]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println()
}"#, &[]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println() else println()
}"#, &[]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println()
}"#, &[]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else println()
}"#, &[]);
    }

    #[test]
    fn single_line_never_existing_braces_are_flagged() {
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else { println() }
}"#, &[("if", 1), ("else", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() }
}"#, &[("if", 1), ("if", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else { println() }
}"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() } else { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn single_line_never_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else println()
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else println()
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println() else println()
}"#, &[("if", 1)]);
    }

    #[test]
    fn single_line_never_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else { println() }
}"#, &[("else", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) { println() }
}"#, &[("if", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println() else { println() }
}"#, &[("else", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) { println() }
}"#, &[("if", 3)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else { println() }
}"#, &[("else", 3)]);
    }

    #[test]
    fn single_line_never_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else println()
}"#, &[("if", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) println()
}"#, &[("if", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) { println() } else println()
}"#, &[("if", 2), ("if", 3)]);
    }

    #[test]
    fn single_line_never_fully_extra_braces_are_flagged() {
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else { println() }
}"#, &[("if", 1), ("else", 1)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() }
}"#, &[("if", 1), ("if", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else { println() }
}"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("never", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() } else { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn single_line_necessary_no_braces_are_accepted() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println()
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else println()
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println()
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else println()
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println()
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else println()
}"#, &[]);
    }

    #[test]
    fn single_line_necessary_existing_braces_are_flagged() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else { println() }
}"#, &[("if", 1), ("else", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() }
}"#, &[("if", 1), ("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else { println() }
}"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() } else { println() }
}"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn single_line_necessary_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else println()
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else println()
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println() else println()
}"#, &[("if", 1)]);
    }

    #[test]
    fn single_line_necessary_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else { println() }
}"#, &[("else", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) { println() }
}"#, &[("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else { println() }
}"#, &[("else", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) { println() }
}"#, &[("if", 3)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else { println() }
}"#, &[("else", 3)]);
    }

    #[test]
    fn single_line_necessary_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else println()
}"#, &[("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) println()
}"#, &[("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) { println() } else println()
}"#, &[("if", 2), ("if", 3)]);
    }

    #[test]
    fn single_line_necessary_existing_braces_are_not_flagged_when_necessary() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println(); println() }
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else { println(); println() }
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) { println(); println() }
}"#, &[]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) println() else { println(); println() }
}"#, &[]);
    }

    #[test]
    fn single_line_necessary_extra_braces_are_flagged_when_not_necessary_first() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println(); println() } else { println() }
}"#, &[("else", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println(); println() } else if (true) { println() }
}"#, &[("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println(); println() } else if (true) println() else { println() }
}"#, &[("else", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println(); println() } else if (true) { println() } else println()
}"#, &[("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println(); println() } else if (true) { println() } else { println() }
}"#, &[("if", 2), ("else", 2)]);
    }

    #[test]
    fn single_line_necessary_extra_braces_are_flagged_when_not_necessary_last() {
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else { println(); println() }
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) { println(); println() }
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else { println(); println() }
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else { println(); println() }
}"#, &[("if", 1)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else { println(); println() }
}"#, &[("if", 2)]);
        test_combinations("necessary", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else { println(); println() }
}"#, &[("if", 1), ("if", 2)]);
    }

    #[test]
    fn single_line_consistent_no_braces_are_accepted() {
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println()
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else println()
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println()
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println() else println()
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println()
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else println()
}"#, &[]);
    }

    #[test]
    fn single_line_consistent_existing_braces_are_flagged() {
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() }
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else { println() }
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() }
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else { println() }
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() }
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) { println() } else if (true) { println() } else { println() }
}"#, &[]);
    }

    #[test]
    fn single_line_consistent_partial_braces_are_flagged_first_branch() {
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() }
}"#, &[]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else println()
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else println()
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) { println() } else if (true) println() else if (true) println() else println()
}"#, &[("if", 1)]);
    }

    #[test]
    fn single_line_consistent_partial_braces_are_flagged_last_branch() {
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else { println() }
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println() else { println() }
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) { println() }
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) println() else if (true) println() else { println() }
}"#, &[("if", 1)]);
    }

    #[test]
    fn single_line_consistent_partial_braces_are_flagged_middle_branches() {
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else println()
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) println()
}"#, &[("if", 1)]);
        test_combinations("consistent", "*", r#"fun main() {
    if (true) println() else if (true) { println() } else if (true) { println() } else println()
}"#, &[("if", 1)]);
    }

    #[test]
    fn multi_line_always_missing_braces_are_flagged() {
        test_combinations("*", "always", r#"                fun main() {
                    if (true)
println()
                }"#, &[("if", 1)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else
    println()
                    }"#, &[("if", 1), ("else", 1)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
                    }"#, &[("if", 1), ("if", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
                    }"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn multi_line_always_existing_braces_are_accepted() {
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else {
    println()
}
                    }"#, &[]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_always_partially_missing_braces_are_flagged_first_branch() {
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else
    println()
                    }"#, &[("else", 1)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else
    println()
                    }"#, &[("if", 2), ("else", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
                    }"#, &[("if", 2), ("if", 3)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn multi_line_always_partially_missing_braces_are_flagged_last_branch() {
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("if", 1), ("if", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3)]);
    }

    #[test]
    fn multi_line_always_partially_missing_braces_are_flagged_middle_branches() {
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1), ("else", 2)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 1), ("if", 3)]);
        test_combinations("*", "always", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1), ("else", 3)]);
    }

    #[test]
    fn multi_line_never_no_braces_are_accepted() {
        test_combinations("*", "never", r#"                fun main() {
                    if (true)
println()
                }"#, &[]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else
    println()
                    }"#, &[]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
                    }"#, &[]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
                    }"#, &[]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[]);
    }

    #[test]
    fn multi_line_never_existing_braces_are_flagged() {
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("else", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn multi_line_never_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[("if", 1)]);
    }

    #[test]
    fn multi_line_never_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 3)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 3)]);
    }

    #[test]
    fn multi_line_never_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true) {
    println()
} else println()
                    }"#, &[("if", 2), ("if", 3)]);
    }

    #[test]
    fn multi_line_never_fully_extra_braces_are_flagged() {
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("else", 1)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("*", "never", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn multi_line_necessary_no_braces_are_accepted() {
        test_combinations("*", "necessary", r#"                fun main() {
                    if (true)
println()
                }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else
    println()
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[]);
    }

    #[test]
    fn multi_line_necessary_existing_braces_are_flagged() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("else", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("else", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 3)]);
    }

    #[test]
    fn multi_line_necessary_partially_extra_braces_are_flagged_first_branch() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[("if", 1)]);
    }

    #[test]
    fn multi_line_necessary_partially_extra_braces_are_flagged_last_branch() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 3)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 3)]);
    }

    #[test]
    fn multi_line_necessary_partially_extra_braces_are_flagged_middle_branches() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 2), ("if", 3)]);
    }

    #[test]
    fn multi_line_necessary_existing_braces_are_not_flagged_when_necessary() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
    println()
}
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else {
    println()
    println()
}
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
    println()
}
                    }"#, &[]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else {
    println()
    println()
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_necessary_extra_braces_are_flagged_when_not_necessary_first() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
    println()
} else {
    println()
}
                    }"#, &[("else", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
    println()
} else if (true) {
    println()
}
                    }"#, &[("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
    println()
} else if (true)
    println()
else {
    println()
}
                    }"#, &[("else", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
    println()
} else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[("if", 2), ("else", 2)]);
    }

    #[test]
    fn multi_line_necessary_extra_braces_are_flagged_when_not_necessary_last() {
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else {
    println()
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else {
    println()
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else {
    println()
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else {
    println()
    println()
}
                    }"#, &[("if", 2)]);
        test_combinations("*", "necessary", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
    println()
}
                    }"#, &[("if", 1), ("if", 2)]);
    }

    #[test]
    fn multi_line_consistent_no_braces_are_accepted() {
        test_combinations("*", "consistent", r#"                fun main() {
                    if (true)
println()
                }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else
    println()
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[]);
    }

    #[test]
    fn multi_line_consistent_existing_braces_are_flagged() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else {
    println()
}
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true) {
    println()
} else if (true) {
    println()
} else {
    println()
}
                    }"#, &[]);
    }

    #[test]
    fn multi_line_consistent_partial_braces_are_flagged_first_branch() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
}
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    println()
} else if (true)
    println()
else if (true)
    println()
else
    println()
                    }"#, &[("if", 1)]);
    }

    #[test]
    fn multi_line_consistent_partial_braces_are_flagged_last_branch() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true) {
    println()
}
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true)
    println()
else if (true)
    println()
else {
    println()
}
                    }"#, &[("if", 1)]);
    }

    #[test]
    fn multi_line_consistent_partial_braces_are_flagged_middle_branches() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true)
    println()
                    }"#, &[("if", 1)]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true)
    println()
else if (true) {
    println()
} else if (true) {
    println()
} else
    println()
                    }"#, &[("if", 1)]);
    }

    #[test]
    fn multi_line_consistent_no_braces_in_chained_expression_are_accepted() {
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    ""
} else if (true) {
    ""
} else {
    ""
}.trim()
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    ""
} else if (true) {
    ""
} else {
    ""
}?.trim()
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    ""
} else if (true) {
    ""
} else {
    ""
} ?: ""
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    true
} else if (true) {
    true
} else {
    true
} && true
                    }"#, &[]);
        test_combinations("*", "consistent", r#"                    fun main() {
                        if (true) {
    1
} else if (true) {
    1
} else {
    1
} or 1
                    }"#, &[]);
    }

    #[test]
    fn nested_nested_ifs_are_flagged_for_consistency() {
        test_combinations("*", "consistent", r#"fun main() {
    if (true) {
        if (true) {
            println()
        } else println()
    } else println()
}"#, &[("if", 1), ("if", 2)]);
    }

    #[test]
    fn nested_only_multiline_ifs_are_are_flagged_complex() {
        test_combinations("never", "always", r#"fun main() {
    if (if (true) true else false)
        if (true) true else false
    else
        println(if (true) true else false)
}"#, &[("if", 1), ("else", 3)]);
    }

    #[test]
    fn nested_only_multiline_ifs_are_are_flagged_simple() {
        test_combinations("never", "always", r#"fun main() {
    if (true)
        if (true) true else false
}"#, &[("if", 1)]);
    }

    #[test]
    fn nested_nested_ifs_are_flagged_for_always() {
        test_combinations("always", "always", r#"fun main() {
    if (if (true) true else false)
        if (true) println() else println()
    else
        println(if (true) true else false)
}"#, &[("if", 1), ("if", 2), ("else", 1), ("if", 3), ("else", 2), ("else", 3), ("if", 4), ("else", 4)]);
    }

    #[test]
    fn nested_nested_ifs_inside_condition_are_flagged_for_always() {
        test_combinations("always", "*", r#"fun main() {
    if (if (if (true) true else false) true else false) println()
}"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 1), ("else", 2)]);
    }

    #[test]
    fn nested_nested_ifs_inside_then_are_flagged_for_always() {
        test_combinations("always", "*", r#"fun main() {
    if (true) if (true) if (true) println() else println() else println() else println()
}"#, &[("if", 1), ("if", 2), ("if", 3), ("else", 1), ("else", 2), ("else", 3)]);
    }

    #[test]
    fn whens_are_not_flagged() {
        test_combinations("*", "*", r#"fun main() {
    when (true) {
        true -> println()
        else -> println()
    }
}"#, &[]);
    }
}
