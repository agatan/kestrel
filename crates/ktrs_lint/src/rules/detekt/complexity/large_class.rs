//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/LargeClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::metrics::lines_of_code::lines_of_code;
use super::{name_or_null, report_at_name};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "LargeClass",
            rule_set: "complexity",
            description: "One class should have one responsibility. Large classes tend to handle many things at once. Split up large classes into smaller classes that are easier to understand.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(LargeClass { meta: meta.clone(), allowed_lines: config.int_or("allowedLines", 600) }),
    }
}

struct LargeClass {
    meta: RuleMeta,
    allowed_lines: i64,
}

impl Rule for LargeClass {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `KtClassOrObject` (enum entries are `KtClass`es too), in preorder.
        let mut classes: Vec<NodeId> = [CLASS, OBJECT_DECLARATION, ENUM_ENTRY].iter().flat_map(|k| ctx.nodes(*k).iter().copied()).collect();
        if classes.is_empty() {
            return;
        }
        classes.sort_unstable();
        // Like LongMethod: after visiting a class, the cached lines of all its descendant classes
        // are subtracted when their sum is positive. Filled backwards with suffix sums, the
        // descendants of `classes[k]` being the range `classes[k + 1..desc_end]`.
        let mut suffix = vec![0i64; classes.len() + 1];
        let mut lines_per_class = vec![0i64; classes.len()];
        for k in (0..classes.len()).rev() {
            let c = classes[k];
            let lines = lines_of_code(t, c) as i64;
            let subtree_end = t.node(c).subtree_end;
            let desc_end = k + 1 + classes[k + 1..].partition_point(|d| d.0 < subtree_end);
            let nested_lines = suffix[k + 1] - suffix[desc_end];
            lines_per_class[k] = if nested_lines > 0 { lines - nested_lines } else { lines };
            suffix[k] = suffix[k + 1] + lines_per_class[k];
        }
        for (k, &c) in classes.iter().enumerate() {
            if lines_per_class[k] > self.allowed_lines {
                let msg = format!("Class {} is too large. Consider splitting it into smaller pieces.", name_or_null(ctx, c));
                report_at_name(ctx, c, msg);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/LargeClassSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, starts, trim_indent};

    fn lint(allowed_lines: u32, code: &str) -> Vec<crate::engine::Issue> {
        lint_with(super::provider(), &format!("allowedLines: {allowed_lines}"), &trim_indent(code))
    }

    #[test]
    fn should_detect_only_the_nested_large_class_which_exceeds_the_allowed_lines() {
        let code = r#"
            class NestedClasses {

                private val i = 0

                class InnerClass {

                    class NestedInnerClass {

                        fun nestedMethod() {
                            fun nestedLocalMethod() {
                                println()
                            }
                            nestedLocalMethod()
                        }
                    }
                }
            }

            /**
             * Top level members must be skipped for LargeClass rule
             */
            val aTopLevelPropertyOfNestedClasses = 0
        "#;
        assert_eq!(starts(&lint(4, code)), vec![(7, 15)]);
    }

    #[test]
    fn should_not_report_anything_in_files_without_classes() {
        let code = r#"
            val i = 0

            fun f() {
                println()
                println()
            }
        "#;
        assert!(lint(2, code).is_empty());
    }

    #[test]
    fn should_not_report_a_class_that_has_exactly_the_allowed_lines() {
        let code = r#"
            class MyClass {
                fun f() {
                    println()
                    println()
                }
            }
        "#;
        assert!(lint(6, code).is_empty());
    }

    #[test]
    fn should_not_report_a_class_that_has_less_than_the_allowed_lines() {
        let code = r#"
            class MyClass {
                fun f() {
                    println()
                }
            }
        "#;
        assert!(lint(6, code).is_empty());
    }
}
