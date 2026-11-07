//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyFirstLineInMethodBlockRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoEmptyFirstLineInMethodBlock.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyFirstLineInMethodBlock",
            rule_set: RULE_SET,
            description: "Reports methods that have an empty first line.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyFirstLineInMethodBlock { meta: meta.clone() }),
    }
}

struct NoEmptyFirstLineInMethodBlock {
    meta: RuleMeta,
}

impl Rule for NoEmptyFirstLineInMethodBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `node.isWhiteSpaceWithNewline20 && node.prevLeaf?.elementType == LBRACE`: visited from the LBRACE side
        // (`prevLeaf`/`nextLeaf` both skip zero-length leaves).
        for &lbrace in ctx.nodes(LBRACE) {
            let Some(node) = tree.kt_next_leaf(lbrace).filter(|n| tree.is_white_space_with_newline(*n)) else {
                continue;
            };
            // `node.isPartOf(FUN)` and, to allow `fun fn() = object : Builder {\n\n fun stuff() = Unit }`,
            // `node.parent?.elementType != CLASS_BODY`.
            if tree.ancestor_of_kind(node, FUN).is_none() || tree.parent(node).is_some_and(|p| tree.kind(p) == CLASS_BODY) {
                continue;
            }
            let text = tree.node_text(node);
            let split: Vec<&str> = text.split('\n').collect();
            if split.len() > 2 {
                let first = split[0];
                let last = split[split.len() - 1];
                emit_with_fix(ctx, node, tree.start(node) + 1, "First line in a method block should not be empty", || {
                    vec![replace(tree, node, format!("{first}\n{last}"))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyFirstLineInMethodBlockRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoEmptyFirstLineInMethodBlock";

    /// Given a block in which the first line is not blank
    #[test]
    fn given_a_block_in_which_the_first_line_is_not_blank() {
        let code = r#"fun bar() {
   val a = 2
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function in which the first line is blank
    #[test]
    fn given_a_function_in_which_the_first_line_is_blank() {
        let code = r#"fun bar() {

   val a = 2
}"#;
        let formattedfunction = r#"fun bar() {
   val a = 2
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "First line in a method block should not be empty")]);
        t.assert_formatted(formattedfunction);
    }

    /// Given an if-statement in a function in which the first line is blank
    #[test]
    fn given_an_if_statement_in_a_function_in_which_the_first_line_is_blank() {
        let code = r#"fun foo() {
    if (false) {

        1
    } else if (true) {

        2
    } else {

        3
    }
}"#;
        let formattedfunction = r#"fun foo() {
    if (false) {
        1
    } else if (true) {
        2
    } else {
        3
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 1, "First line in a method block should not be empty"),
            (6, 1, "First line in a method block should not be empty"),
            (9, 1, "First line in a method block should not be empty"),
        ]);
        t.assert_formatted(formattedfunction);
    }

    /// Given a class declaration starting with an empty line is allowed
    #[test]
    fn given_a_class_declaration_starting_with_an_empty_line_is_allowed() {
        let code = r#"class A {

    fun bar() {
       val a = 2
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 655 - Given an anonymous object starting with a blank line is allowed
    #[test]
    fn issue_655_given_an_anonymous_object_starting_with_a_blank_line_is_allowed() {
        let code = r#"fun fooBuilder() = object : Foo {

    override fun foo() {
        bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
