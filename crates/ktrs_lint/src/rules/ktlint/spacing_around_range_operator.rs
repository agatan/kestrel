//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundRangeOperatorRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundRangeOperator.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundRangeOperator",
            rule_set: RULE_SET,
            description: "Reports spaces around range operator",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundRangeOperator { meta: meta.clone() }),
    }
}

struct SpacingAroundRangeOperator {
    meta: RuleMeta,
}

impl Rule for SpacingAroundRangeOperator {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        // `elementTypeDescription()`: the `KtSingleValueToken` value.
        for (kind, op) in [(RANGE, ".."), (RANGE_UNTIL, "..<")] {
            for &node in ctx.nodes(kind) {
                let tree = ctx.tree;
                let prev = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space(*p));
                let next = tree.kt_next_leaf(node).filter(|n| tree.is_white_space(*n));
                match (prev, next) {
                    (Some(p), Some(n)) => {
                        emit_with_fix(ctx, node, tree.start(node), format!("Unexpected spacing around \"{op}\""), || {
                            vec![remove(tree, p), remove(tree, n)]
                        })
                    }
                    (Some(p), None) => {
                        emit_with_fix(ctx, node, tree.start(p), format!("Unexpected spacing before \"{op}\""), || {
                            vec![remove(tree, p)]
                        })
                    }
                    (None, Some(n)) => {
                        emit_with_fix(ctx, node, tree.start(n), format!("Unexpected spacing after \"{op}\""), || {
                            vec![remove(tree, n)]
                        })
                    }
                    (None, None) => {}
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundRangeOperatorRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundRangeOperator";

    /// Given a range
    #[test]
    fn given_a_range() {
        let code = r#"val foo1 = (1..12 step 2).last
val foo2 = (1.. 12 step 2).last
val foo3 = (1 .. 12 step 2).last
val foo4 = (1 ..12 step 2).last
fun foo() {
    for (i in 1..4) print(i)
}"#;
        let formattedcode = r#"val foo1 = (1..12 step 2).last
val foo2 = (1..12 step 2).last
val foo3 = (1..12 step 2).last
val foo4 = (1..12 step 2).last
fun foo() {
    for (i in 1..4) print(i)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 16, "Unexpected spacing after \"..\""),
            (3, 15, "Unexpected spacing around \"..\""),
            (4, 14, "Unexpected spacing before \"..\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a range in a for loop
    #[test]
    fn given_a_range_in_a_for_loop() {
        let code = r#"fun foo() {
    for (i in 1..4) print(i)
    for (i in 1.. 4) print(i)
    for (i in 1 .. 4) print(i)
    for (i in 1 ..4) print(i)
}"#;
        let formattedcode = r#"fun foo() {
    for (i in 1..4) print(i)
    for (i in 1..4) print(i)
    for (i in 1..4) print(i)
    for (i in 1..4) print(i)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 18, "Unexpected spacing after \"..\""),
            (4, 17, "Unexpected spacing around \"..\""),
            (5, 16, "Unexpected spacing before \"..\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a rangeUntil operator
    #[test]
    fn given_a_rangeuntil_operator() {
        let code = r#"@OptIn(ExperimentalStdlibApi::class)
fun foo(int: Int): String =
    when (int) {
        in 10..<20 -> "A"
        in 20..< 30 -> "B"
        in 30 ..< 40 -> "C"
        in 40 ..<50 -> "D"
        else -> "unknown"
    }"#;
        let formattedcode = r#"@OptIn(ExperimentalStdlibApi::class)
fun foo(int: Int): String =
    when (int) {
        in 10..<20 -> "A"
        in 20..<30 -> "B"
        in 30..<40 -> "C"
        in 40..<50 -> "D"
        else -> "unknown"
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 17, "Unexpected spacing after \"..<\""),
            (6, 15, "Unexpected spacing around \"..<\""),
            (7, 14, "Unexpected spacing before \"..<\""),
        ]);
        t.assert_formatted(formattedcode);
    }
}
