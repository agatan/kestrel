//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/LongMethod.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::metrics::lines_of_code::lines_of_code;
use super::{name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "LongMethod",
            rule_set: "complexity",
            description: "One method should have one responsibility. Long methods tend to handle many things at once. Prefer smaller methods to make them easier to understand.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(LongMethod { meta: meta.clone(), allowed_lines: config.int_or("allowedLines", 60) }),
    }
}

struct LongMethod {
    meta: RuleMeta,
    allowed_lines: i64,
}

impl Rule for LongMethod {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let functions = ctx.nodes(FUN);
        // detekt caches per function the lines of its body (of the whole function when nested)
        // and, after visiting its subtree, subtracts the cached values of *all* descendant
        // functions (`PsiTreeUtil.findChildrenOfType`) when that sum is positive. Descendants
        // come later in preorder, so we fill the cache backwards; `suffix[k]` is the sum of the
        // cached values of `functions[k..]`, and the descendants of `functions[k]` are the
        // contiguous range `functions[k + 1..desc_end]`.
        let mut cache = vec![0i64; functions.len()];
        let mut suffix = vec![0i64; functions.len() + 1];
        let mut report_lines = vec![0i64; functions.len()];
        for k in (0..functions.len()).rev() {
            let f = functions[k];
            let is_nested = t.ancestor_of_kind(f, FUN).is_some();
            let body = t.body_expression(f);
            let body_lines = body.map_or(0, |b| lines_of_code(t, b)) as i64;
            let lines = if is_nested { lines_of_code(t, f) as i64 } else { body_lines };
            let subtree_end = t.node(f).subtree_end;
            let desc_end = k + 1 + functions[k + 1..].partition_point(|d| d.0 < subtree_end);
            let nested_lines = suffix[k + 1] - suffix[desc_end];
            cache[k] = if nested_lines > 0 { lines - nested_lines } else { lines };
            suffix[k] = suffix[k + 1] + cache[k];
            // postVisit: nested functions are judged by their (unadjusted) body lines.
            report_lines[k] = if is_nested { body_lines } else { cache[k] };
        }
        for (k, &f) in functions.iter().enumerate() {
            let lines = report_lines[k];
            if lines > self.allowed_lines {
                let msg = format!(
                    "The function {} is too long ({lines}). The maximum length is {}.",
                    name_as_safe_name(ctx, f),
                    self.allowed_lines
                );
                report_at_name(ctx, f, msg);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/LongMethodSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, reported_texts, trim_indent};

    const CONFIG: &str = "allowedLines: 5";

    fn assert_reported(code: &str, expected: &[&str]) {
        let code = trim_indent(code);
        let findings = lint_with(super::provider(), CONFIG, &code);
        let mut texts = reported_texts(&findings, &code);
        texts.sort();
        let mut expected = expected.to_vec();
        expected.sort();
        assert_eq!(texts, expected);
    }

    #[test]
    fn should_find_two_long_methods() {
        let code = r#"
            fun longMethod() { // 6 lines
                println()
                println()
                println()
                println()

                fun nestedLongMethod() { // 6 lines
                    println()
                    println()
                    println()
                    println()
                }
            }
        "#;
        assert_reported(code, &["longMethod", "nestedLongMethod"]);
    }

    #[test]
    fn should_not_find_too_long_methods() {
        let code = r#"
            fun methodOk() { // 3 lines
                println()
                fun localMethodOk() { // 4 lines
                    println()
                    println()
                }
            }
        "#;
        assert_reported(code, &[]);
    }

    #[test]
    fn should_not_find_too_long_method_with_params_on_newlines() {
        let code = r#"
            fun methodWithParams(
                param1: String
            ) { // 4 lines
                println()
                println()
            }
        "#;
        assert_reported(code, &[]);
    }

    #[test]
    fn should_find_too_long_method_with_params_on_newlines() {
        let code = r#"
            fun longMethodWithParams(
                param1: String
            ) { // 6 lines
                println()
                println()
                println()
                println()
            }
        "#;
        assert_reported(code, &["longMethodWithParams"]);
    }

    #[test]
    fn should_find_long_method_with_method_call_with_params_on_separate_lines() {
        let code = r#"
            fun longMethod(
                x1: Int,
                x2: Int,
                y1: Int,
                y2: Int
            ) { // 8 lines
                listOf(
                    x1,
                    y1,
                    x2,
                    y2
                )
            }
        "#;
        assert_reported(code, &["longMethod"]);
    }

    #[test]
    fn should_find_two_long_methods_with_params_on_separate_lines() {
        let code = r#"
            fun longMethod(
                param1: String
            ) { // 6 lines
                println()
                println()
                println()
                println()

                fun nestedLongMethod(
                    param1: String
                ) { // 6 lines
                    println()
                    println()
                    println()
                    println()
                }
            }
        "#;
        assert_reported(code, &["longMethod", "nestedLongMethod"]);
    }

    #[test]
    fn should_find_nested_long_methods_with_params_on_separate_lines() {
        let code = r#"
            fun longMethod(
                param1: String
            ) { // 5 lines
                println()
                println()
                println()

                fun nestedLongMethod(
                    param1: String
                ) { // 6 lines
                    println()
                    println()
                    println()
                    println()
                }
            }
        "#;
        assert_reported(code, &["nestedLongMethod"]);
    }
}
