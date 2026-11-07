//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/NestedBlockDepth.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::metrics::cyclomatic_complexity::{first_lambda_has_body, is_used_for_nesting};
use super::{name_or_null, outermost_functions, report_at_name};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const NESTING_FUNCTIONS: &[&str] = &["run", "let", "apply", "with", "use", "forEach"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NestedBlockDepth",
            rule_set: "complexity",
            description: "Excessive nesting leads to hidden complexity. Prefer extracting code to make it easier to understand.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(NestedBlockDepth { meta: meta.clone(), allowed_depth: config.int_or("allowedDepth", 4) }),
    }
}

struct NestedBlockDepth {
    meta: RuleMeta,
    allowed_depth: i64,
}

/// `FunctionDepthVisitor(allowedDepth).isTooDeep` after visiting `function`. The depth is the
/// number of enclosing nodes that incremented it, tracked as a stack of their subtree ends.
fn is_too_deep(t: &SyntaxTree, function: NodeId, allowed_depth: i64) -> bool {
    let mut depth_ends: Vec<u32> = Vec::new();
    let end = t.node(function).subtree_end;
    let mut i = function.0;
    while i < end {
        while depth_ends.last().is_some_and(|e| *e <= i) {
            depth_ends.pop();
        }
        let id = NodeId(i);
        let inc = match t.kind(id) {
            // `else if (...)` must not count twice (#51): ifs directly in a then/else/loop body
            // (`KtContainerNodeForControlStructureBody`) do not increment.
            IF => !t.parent(id).is_some_and(|p| matches!(t.kind(p), THEN | ELSE | BODY)),
            FOR | WHILE | DO_WHILE | WHEN | TRY => true,
            CALL_EXPRESSION => {
                // `visitCallExpression` only descends into calls of nesting functions.
                if !is_used_for_nesting(t, id, NESTING_FUNCTIONS) {
                    i = t.node(id).subtree_end;
                    continue;
                }
                first_lambda_has_body(t, id)
            }
            _ => false,
        };
        if inc {
            if depth_ends.len() as i64 + 1 > allowed_depth {
                return true;
            }
            depth_ends.push(t.node(id).subtree_end);
        }
        i += 1;
    }
    false
}

impl Rule for NestedBlockDepth {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for f in outermost_functions(ctx) {
            if is_too_deep(t, f, self.allowed_depth) {
                let msg = format!("Function {} is nested too deeply.", name_or_null(ctx, f));
                report_at_name(ctx, f, msg);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/NestedBlockDepthSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, text_locations, trim_indent};

    const CONFIG: &str = "allowedDepth: 3";

    fn lint(code: &str) -> Vec<crate::engine::Issue> {
        lint_with(super::provider(), CONFIG, &trim_indent(code))
    }

    #[test]
    fn should_ignore_class_nesting_levels() {
        let code = r#"
            class NestedClasses {

                class InnerClass {

                    class NestedInnerClass {

                        fun nestedLongMethod() {
                            if (true) {
                                if (true) {
                                    if (true) {
                                        5.run {
                                            this.let {
                                                listOf(1, 2, 3).map { it * 2 }
                                                    .groupBy(Int::toString, Int::toString)
                                            }
                                        }
                                    }
                                }
                            }

                            try {
                                for (i in 1..5) {
                                    when (i) {
                                        1 -> print(1)
                                    }
                                }
                            } finally {

                            }

                            fun nestedLocalMethod() {
                                println()
                            }
                            nestedLocalMethod()
                        }
                    }
                }
            }
        "#;
        assert_eq!(lint(code).len(), 1);
    }

    #[test]
    fn should_detect_too_nested_block_depth() {
        let code = r#"
            fun f() {
                if (true) {
                    if (true) {
                        if (true) {
                            if (true) {
                            }
                        }
                    }
                }
            }
        "#;
        assert_eq!(text_locations(&lint(code)), vec![(4, 5)]);
    }

    #[test]
    fn should_not_detect_valid_nested_block_depth() {
        let code = r#"
            fun f() {
                if (true) {
                    if (true) {
                        if (true) {
                        }
                    }
                }
            }
        "#;
        assert!(lint(code).is_empty());
    }

    #[test]
    fn does_not_report_valid_nested_if_else_branches() {
        let code = r#"
            fun f() {
                if (true) {
                    if (true) {
                    } else if (true) {
                        if (true) {
                        }
                    }
                }
            }
        "#;
        assert!(lint(code).is_empty());
    }

    #[test]
    fn reports_deeply_nested_if_else_branches() {
        let code = r#"
            fun f() {
                if (true) {
                    if (true) {
                    } else if (true) {
                        if (true) {
                            if (true) {
                            }
                        }
                    }
                }
            }
        "#;
        assert_eq!(lint(code).len(), 1);
    }
}
