//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/EnumWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper EnumWrapping.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EnumWrapping",
            rule_set: RULE_SET,
            description: "An enum should be a single line, or each enum entry has to be placed on a separate line.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(EnumWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct EnumWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for EnumWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if !tree.has_modifier(class, ENUM_KEYWORD) {
                continue;
            }
            if let Some(class_body) = tree.find_child(class, CLASS_BODY) {
                self.visit_enum_class(ctx, class, class_body);
            }
        }
    }
}

impl EnumWrapping {
    /// `visitEnumClass`; `class` is the visited node (finding entity).
    fn visit_enum_class(&self, ctx: &mut FileContext<'_>, class: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let comment_before_first_enum_entry = self.wrap_comment_before_first_enum_entry(ctx, class, node);
        if comment_before_first_enum_entry
            || tree.text_contains(node, '\n')
            || has_annotated_enum_entry(tree, node)
            || has_commented_enum_entry(tree, node)
        {
            self.wrap_enum_entries(ctx, class, node);
            self.wrap_closing_brace(ctx, class, node);
        }
        self.add_blank_line_between_enum_entries_and_other_declarations(ctx, class, node);
    }

    fn wrap_comment_before_first_enum_entry(&self, ctx: &mut FileContext<'_>, class: NodeId, node: NodeId) -> bool {
        let tree = ctx.tree;
        let Some(first_enum_entry) = tree.find_child(node, ENUM_ENTRY).map(|e| tree.first_child_leaf_or_self(e)) else {
            return false;
        };
        let comment = tree
            .leaves_forwards_including_self(tree.first_child_leaf_or_self(node))
            .take_while(|l| *l != first_enum_entry)
            .find(|l| tree.is_part_of_comment(*l));
        if let Some(comment) = comment {
            let expected_indent = self.indent_config.child_indent_of(tree, node);
            if tree.kt_prev_leaf(comment).map(|p| tree.node_text(p)) != Some(expected_indent.as_str()) {
                emit_with_fix(ctx, class, tree.start(node), "Expected a (single) newline before comment", || {
                    vec![upsert_whitespace_before(tree, comment, self.indent_config.sibling_indent_of(tree, node))]
                });
                return true;
            }
        }
        false
    }

    fn wrap_enum_entries(&self, ctx: &mut FileContext<'_>, class: NodeId, node: NodeId) {
        let tree = ctx.tree;
        for entry in tree.children(node).filter(|c| tree.kind(*c) == ENUM_ENTRY) {
            self.wrap_enum_entry(ctx, class, entry);
        }
    }

    fn wrap_enum_entry(&self, ctx: &mut FileContext<'_>, class: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let prev_leaf = tree
            .kt_prev_leaf_matching(node, |l| !tree.is_part_of_comment(l) && !tree.is_white_space_without_newline(l))
            .filter(|l| !tree.is_white_space_with_newline(*l));
        if let Some(prev_leaf) = prev_leaf {
            emit_with_fix(ctx, class, tree.start(node), "Enum entry should start on a separate line", || {
                vec![upsert_whitespace_after(tree, prev_leaf, self.indent_config.sibling_indent_of(tree, node))]
            });
        }
    }

    fn wrap_closing_brace(&self, ctx: &mut FileContext<'_>, class: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let Some(rbrace) = tree.find_child(node, RBRACE) else {
            return;
        };
        let expected_indent = self.indent_config.parent_indent_of(tree, node);
        if tree.kt_prev_leaf(rbrace).map(|p| tree.node_text(p)) != Some(expected_indent.as_str()) {
            emit_with_fix(ctx, class, tree.start(rbrace), "Expected newline before '}'", || {
                vec![upsert_whitespace_before(tree, rbrace, expected_indent.clone())]
            });
        }
    }

    fn add_blank_line_between_enum_entries_and_other_declarations(
        &self,
        ctx: &mut FileContext<'_>,
        class: NodeId,
        node: NodeId,
    ) {
        let tree = ctx.tree;
        let Some(last_entry) = tree.children(node).filter(|c| tree.kind(*c) == ENUM_ENTRY).last() else {
            return;
        };
        let Some(next_sibling) = tree.next_sibling_matching(last_entry, |s| !tree.is_part_of_comment(s)) else {
            return;
        };
        if tree.next_code_sibling(next_sibling).is_some_and(|s| tree.kind(s) == RBRACE) {
            return;
        }
        let mut expected_indent = String::from("\n");
        expected_indent.push_str(&self.indent_config.sibling_indent_of(tree, node));
        if tree.node_text(next_sibling) != expected_indent {
            emit_with_fix(
                ctx,
                class,
                tree.start(next_sibling) + 1,
                "Expected blank line between enum entries and other declaration(s)",
                || vec![upsert_whitespace_before(tree, next_sibling, expected_indent.clone())],
            );
        }
    }
}

fn has_annotated_enum_entry(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).filter(|c| tree.kind(*c) == ENUM_ENTRY).any(|e| {
        tree.find_child(e, MODIFIER_LIST).is_some_and(|ml| tree.children(ml).any(|c| tree.kind(c) == ANNOTATION_ENTRY))
    })
}

/// `hasCommentedEnumEntry`: any child of the class body (not only enum entries) with a comment child.
fn has_commented_enum_entry(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).any(|c| tree.children(c).any(|cc| tree.is_part_of_comment(cc)))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/EnumWrappingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "EnumWrapping";

    /// Given a single line enum class which does not need to be wrapped
    #[test]
    fn given_a_single_line_enum_class_which_does_not_need_to_be_wrapped() {
        let code = r#"enum class Foo { A, B, C, D }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multi line enum class which does not need to be wrapped
    #[test]
    fn given_a_multi_line_enum_class_which_does_not_need_to_be_wrapped() {
        let code = r#"enum class Foo {
    A,
    B,
    C,
    D
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an annotated enum entry > Given an enum class with an enum entry with a single annotation
    #[test]
    fn given_an_annotated_enum_entry_given_an_enum_class_with_an_enum_entry_with_a_single_annotat() {
        let code = r#"enum class Foo { @Bar BAR }"#;
        let formattedcode = r#"enum class Foo {
    @Bar BAR
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Enum entry should start on a separate line"),
            (1, 27, "Expected newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotated enum entry > Given an enum class with multiple annotated enum entries
    #[test]
    fn given_an_annotated_enum_entry_given_an_enum_class_with_multiple_annotated_enum_entries() {
        let code = r#"enum class Foo { A, @Bar1 B, @Bar1 @Bar2 C, @Bar3("bar3") @Bar1 D }"#;
        // ktlint's expected output also wraps the annotations, which is done by the additional
        // AnnotationRule (not part of this port); this is the output of this rule alone.
        let formattedcode = r#"enum class Foo {
    A,
    @Bar1 B,
    @Bar1 @Bar2 C,
    @Bar3("bar3") @Bar1 D
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Enum entry should start on a separate line"),
            (1, 21, "Enum entry should start on a separate line"),
            (1, 30, "Enum entry should start on a separate line"),
            (1, 45, "Enum entry should start on a separate line"),
            (1, 67, "Expected newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline enum class then each entry should be on a separate line
    #[test]
    fn given_a_multiline_enum_class_then_each_entry_should_be_on_a_separate_line() {
        let code = r#"enum class Foo {
    A, B
}"#;
        let formattedcode = r#"enum class Foo {
    A,
    B
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 8, "Enum entry should start on a separate line")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a enum class without blank line between enum entries and other declarations
    #[test]
    fn given_a_enum_class_without_blank_line_between_enum_entries_and_other_declarations() {
        let code = r#"enum class Foo {
    A,
    B;
    fun foo() = "foo"
}"#;
        let formattedcode = r#"enum class Foo {
    A,
    B;

    fun foo() = "foo"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 1, "Expected blank line between enum entries and other declaration(s)")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an enum with comments > Given a single line enum class containing a block comment but not entries
    #[test]
    fn given_an_enum_with_comments_given_a_single_line_enum_class_containing_a_block_comment_but() {
        let code = r#"enum class Foo { /* empty */ }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an enum with comments > Given a single line enum class with a block comment before the enum entries
    #[test]
    fn given_an_enum_with_comments_given_a_single_line_enum_class_with_a_block_comment_before_the() {
        let code = r#"enum class Foo { /* comment */ A, B }"#;
        let formattedcode = r#"enum class Foo {
    /* comment */ A,
    B
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 16, "Expected a (single) newline before comment"),
            (1, 32, "Enum entry should start on a separate line"),
            (1, 35, "Enum entry should start on a separate line"),
            (1, 37, "Expected newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
        t.assert_formatted(formattedcode);
    }

    /// Given an enum with comments > Given a single line enum class with a block comment after an enum entry
    #[test]
    fn given_an_enum_with_comments_given_a_single_line_enum_class_with_a_block_comment_after_an_e() {
        let code = r#"enum class Foo { A /* comment */, B }"#;
        let formattedcode = r#"enum class Foo {
    A /* comment */,
    B
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Enum entry should start on a separate line"),
            (1, 35, "Enum entry should start on a separate line"),
            (1, 37, "Expected newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an enum with comments > Given a single line enum class with a block comments before an enum entry
    #[test]
    fn given_an_enum_with_comments_given_a_single_line_enum_class_with_a_block_comments_before_an() {
        let code = r#"enum class Foo { A, /* comment */ B }"#;
        let formattedcode = r#"enum class Foo {
    A,
    /* comment */ B
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Enum entry should start on a separate line"),
            (1, 35, "Enum entry should start on a separate line"),
            (1, 37, "Expected newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an enum with comments > Given a single line enum class with a block comment after the last enum entry
    #[test]
    fn given_an_enum_with_comments_given_a_single_line_enum_class_with_a_block_comment_after_the() {
        let code = r#"enum class Foo { A, B /* comment */ }"#;
        let formattedcode = r#"enum class Foo {
    A,
    B /* comment */
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Enum entry should start on a separate line"),
            (1, 21, "Enum entry should start on a separate line"),
            (1, 37, "Expected newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an enum class without body
    #[test]
    fn given_an_enum_class_without_body() {
        let code = r#"enum class Foo"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an enum class without enum entries in the body
    #[test]
    fn given_an_enum_class_without_enum_entries_in_the_body() {
        let code = r#"enum class Foo {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2510 - Given an enum class with comment before the first entry
    #[test]
    fn issue_2510_given_an_enum_class_with_comment_before_the_first_entry() {
        let code = r#"enum class FooBar {

    // Some comment about FooBar

    // Foo
    Foo,
}"#;
        let formattedcode = r#"enum class FooBar {
    // Some comment about FooBar

    // Foo
    Foo,
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 19, "Expected a (single) newline before comment")]);
        t.assert_formatted(formattedcode);
    }


}
