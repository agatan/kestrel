//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundDotRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundDot.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundDot",
            rule_set: RULE_SET,
            description: "Reports spaces around member invocation operator (dot).",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundDot { meta: meta.clone() }),
    }
}

struct SpacingAroundDot {
    meta: RuleMeta,
}

impl Rule for SpacingAroundDot {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `node is LeafPsiElement && node.isCode && node.textMatches(".")`: only DOT tokens have
        // the text "." (comments and string parts are not code / have other kinds).
        for &node in ctx.nodes(DOT) {
            if let Some(prev) = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space_without_newline(*p)) {
                emit_with_fix(ctx, node, tree.start(prev), "Unexpected spacing before \".\"", || vec![remove(tree, prev)]);
            }
            if let Some(next) = tree.kt_next_leaf(node).filter(|n| tree.is_white_space(*n)) {
                emit_with_fix(ctx, node, tree.start(next), "Unexpected spacing after \".\"", || vec![remove(tree, next)]);
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundDotRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundDot";

    #[test]
    fn extension_function_space_before_dot() {
        let t = lint(ID, r#"fun String .foo() = "foo . ""#);
        t.assert_violations(&[(1, 11, "Unexpected spacing before \".\"")]);
        t.assert_formatted(r#"fun String.foo() = "foo . ""#);
    }

    #[test]
    fn extension_function_space_after_dot() {
        let t = lint(ID, r#"fun String. foo() = "foo . ""#);
        t.assert_violations(&[(1, 12, "Unexpected spacing after \".\"")]);
        t.assert_formatted(r#"fun String.foo() = "foo . ""#);
    }

    #[test]
    fn extension_function_space_before_and_after_dot() {
        let t = lint(ID, r#"fun String . foo() = "foo . ""#);
        t.assert_violations(&[(1, 11, "Unexpected spacing before \".\""), (1, 13, "Unexpected spacing after \".\"")]);
        t.assert_formatted(r#"fun String.foo() = "foo . ""#);
    }

    #[test]
    fn range_operator_with_spaces() {
        lint(ID, "val foo1 = (2 .. 10).toSet()\nval foo2 = (2..10).toSet()").assert_no_violations();
    }

    #[test]
    fn space_before_dot_in_chained_call() {
        let t = lint(ID, "val foo = (2..10) .map { it * 2 }.toSet()");
        t.assert_violations(&[(1, 18, "Unexpected spacing before \".\"")]);
        t.assert_formatted("val foo = (2..10).map { it * 2 }.toSet()");
    }

    #[test]
    fn space_after_dot_in_chained_call() {
        let code = "val foo1 = (2 .. 10). map { it * 2 }.toSet()
val foo2 = (2 .. 10) // some comment
    . map { it * 2 }.toSet()
val foo3 = (2 .. 10)
     // some comment
    . map { it * 2 }.toSet()";
        let formatted = "val foo1 = (2 .. 10).map { it * 2 }.toSet()
val foo2 = (2 .. 10) // some comment
    .map { it * 2 }.toSet()
val foo3 = (2 .. 10)
     // some comment
    .map { it * 2 }.toSet()";
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 22, "Unexpected spacing after \".\""),
            (3, 6, "Unexpected spacing after \".\""),
            (6, 6, "Unexpected spacing after \".\""),
        ]);
        t.assert_formatted(formatted);
    }

    #[test]
    fn comments_including_dots() {
        let code = "fun foo() { //
    /**.*/
    generateSequence(locate(dir)) { seed -> locate(seed.parent.parent) } // seed.parent == .editorconfig dir
        .map { it to lazy { load(it) } }
}";
        lint(ID, code).assert_no_violations();
    }
}
