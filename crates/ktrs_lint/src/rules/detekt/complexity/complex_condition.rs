//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/ComplexCondition.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ComplexCondition",
            rule_set: "complexity",
            description: "Complex conditions should be simplified and extracted into well-named methods if necessary.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ComplexCondition { meta: meta.clone(), allowed_conditions: config.int_or("allowedConditions", 3) })
        },
    }
}

struct ComplexCondition {
    meta: RuleMeta,
    allowed_conditions: i64,
}

impl Rule for ComplexCondition {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [IF, WHILE, DO_WHILE] {
            for &expr in ctx.nodes(kind) {
                let Some(condition) = t.first_child_of_kind(expr, CONDITION).and_then(|c| t.first_expression_child(c)) else {
                    continue;
                };
                // `collectDescendantsOfType<KtBinaryExpression>()` includes the condition itself.
                let mut binary_count = 0;
                // The first longest one (by UTF-16 length); disjoint candidates are visited in
                // the same order as detekt's postorder collection.
                let mut longest: Option<(usize, &str)> = None;
                for b in std::iter::once(condition).chain(t.descendants(condition)) {
                    if t.kind(b) != BINARY_EXPRESSION {
                        continue;
                    }
                    binary_count += 1;
                    let text = t.node_text(b);
                    let len = text.encode_utf16().count();
                    if longest.is_none_or(|(l, _)| len > l) {
                        longest = Some((len, text));
                    }
                }
                let Some((_, condition_string)) = longest.filter(|_| binary_count > 1) else {
                    continue;
                };
                let count = condition_string.matches("&&").count() as i64 + condition_string.matches("||").count() as i64 + 1;
                if count > self.allowed_conditions {
                    ctx.report(
                        condition,
                        format!(
                            "This condition is too complex ({count}). The defined maximum number of allowed conditions is set to '{}'",
                            self.allowed_conditions
                        ),
                    );
                }
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/ComplexConditionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, trim_indent};

    const CONFIG: &str = "allowedConditions: 4";

    fn count(code: &str) -> usize {
        lint_with(super::provider(), CONFIG, &trim_indent(code)).len()
    }

    #[test]
    fn should_report_complex_conditions_exceeding_allowed_complexity() {
        let code = r#"
           val a = if (5 > 4 && 4 < 6 || (3 < 5 || 2 < 5)) { 42 } else { 24 }

           fun complexConditions() {
               while (5 > 4 && 4 < 6 || (3 < 5 || 2 < 5) && 2 % 2 == 0) {}
               do { } while (5 > 4 && 4 < 6 || (3 < 5 || 2 < 5))
           }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn should_not_report_conditions_that_has_exactly_the_allowed_complexity() {
        let code = r#"
            val a = if (5 > 4 && 4 < 6 || (3 < 5 || 2 < 5)) { 42 } else { 24 }

            fun complexConditions() {
                while (5 > 4 && 4 < 6 || (3 < 5 || 2 < 5)) {}
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn should_not_report_conditions_that_are_below_the_allowed_complexity() {
        let code = r#"
             fun simpleCondition(a: Int): Boolean {
                 if(a == 1) {
                     return true
                 }
                 return false
             }
        "#;
        assert_eq!(count(code), 0);
    }
}
