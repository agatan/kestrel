//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyFirstLineInClassBodyRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper
//! NoEmptyFirstLineInClassBody.kt (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyFirstLineInClassBody",
            rule_set: RULE_SET,
            description: "Disallow blank lines at start of a class body.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(NoEmptyFirstLineInClassBody { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct NoEmptyFirstLineInClassBody {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for NoEmptyFirstLineInClassBody {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(CLASS_BODY) {
            // `node.firstChildNode /* LBRACE */ .nextLeaf` (for a composite first child, ktlint's `nextLeaf` is its
            // first leaf).
            let Some(first) = tree.first_child(node) else { continue };
            let Some(whitespace) = tree.kt_next_leaf(first).filter(|w| tree.is_white_space_with_newline(*w)) else {
                continue;
            };
            let count_newlines = tree.node_text(whitespace).matches('\n').count();
            if count_newlines > 1 {
                emit_with_fix(ctx, node, tree.start(whitespace) + 1, "Class body should not start with blank line", || {
                    vec![replace(tree, whitespace, self.indent_config.child_indent_of(tree, node))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoEmptyFirstLineInClassBodyRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoEmptyFirstLineInClassBody";

    /// Given a class body that does not start with a blank line
    #[test]
    fn given_a_class_body_that_does_not_start_with_a_blank_line() {
        let code = r#"class Foo {
    val foo = "foo"
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given a class without body
    #[test]
    fn given_a_class_without_body() {
        let code = r#"class Foo

val foo = "foo""#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }

    /// Given a class body starting with a blank line
    #[test]
    fn given_a_class_body_starting_with_a_blank_line() {
        let code = r#"class Foo {

    val foo = "foo"
}"#;
        let formattedcode = r#"class Foo {
    val foo = "foo"
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(2, 1, "Class body should not start with blank line")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a nested class body starting with a blank line
    #[test]
    fn given_a_nested_class_body_starting_with_a_blank_line() {
        let code = r#"class Bar {
    class Foo {

        val foo = "foo"
    }
}"#;
        let formattedcode = r#"class Bar {
    class Foo {
        val foo = "foo"
    }
}"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_violations(&[(3, 1, "Class body should not start with blank line")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a non-ktlint-official code style and a class body starting with a blank line then do not return a lint violation
    ///
    /// Wrapper semantics: ktlint only skips `Rule.OfficialCodeStyle` rules for other code styles when they are not
    /// enabled explicitly; under detekt the rule runs whenever it is active, so both code styles report (this merges
    /// the upstream test with the "rule has been enabled explicitly" variant).
    #[test]
    fn given_a_non_ktlint_official_code_style_and_a_class_body_starting_with_a_blank_line() {
        let code = r#"class Foo {

    val foo = "foo"
}"#;
        let formattedcode = r#"class Foo {
    val foo = "foo"
}"#;
        for style in ["android_studio", "intellij_idea"] {
            let t = lint(ID, code).code_style(style);
            t.assert_violations(&[(2, 1, "Class body should not start with blank line")]);
            t.assert_formatted(formattedcode);
        }
    }
}
