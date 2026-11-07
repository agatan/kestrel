//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ThenSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper ThenSpacing.kt (detekt contributors; Apache
//! License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, insert_at, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThenSpacing",
            rule_set: RULE_SET,
            description: "Enforces consistent spacing around the `then` block in an `if`-statement",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ThenSpacing { meta: meta.clone() }),
    }
}

struct ThenSpacing {
    meta: RuleMeta,
}

impl Rule for ThenSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(THEN) {
            // `prevSibling20.isWhiteSpace20` (false when there is no previous sibling).
            if !tree.prev_sibling(node).is_some_and(|p| tree.is_white_space(p)) {
                emit_with_fix(ctx, node, tree.start(node), "Expected a whitespace before 'then' block", || {
                    match tree.kt_prev_leaf(node) {
                        Some(prev) => vec![upsert_whitespace_after(tree, prev, " ")],
                        None => Vec::new(),
                    }
                });
            }
            if tree.next_sibling(node).is_some_and(|n| !tree.is_white_space(n)) {
                let last_leaf = tree.last_leaf(node);
                emit_with_fix(ctx, node, tree.end(last_leaf), "Expected a whitespace after 'then' block", || {
                    // `lastLeafInThen.upsertWhitespaceAfterMe(" ")`: the next sibling of the then
                    // block is not whitespace, so a space is inserted after it.
                    vec![insert_at(tree.end(node), " ")]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ThenSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "ThenSpacing";

    /// Given a then block without spacing
    #[test]
    fn given_a_then_block_without_spacing() {
        let code = r#"fun foo() {
    if (true)true
    if (true)(0)else (1)
    if (true)print(0)else (1)
}"#;
        let formattedcode = r#"fun foo() {
    if (true) true
    if (true) (0) else (1)
    if (true) print(0) else (1)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 14, "Expected a whitespace before 'then' block"),
            (3, 14, "Expected a whitespace before 'then' block"),
            (3, 17, "Expected a whitespace after 'then' block"),
            (4, 14, "Expected a whitespace before 'then' block"),
            (4, 22, "Expected a whitespace after 'then' block"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
