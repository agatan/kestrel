//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ModifierListSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper settings from detekt-rules-ktlint-wrapper ModifierListSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, replace, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ModifierListSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing between the modifiers in and after the last modifier in a modifier list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ModifierListSpacing { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct ModifierListSpacing {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for ModifierListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(MODIFIER_LIST) {
            for child in tree.children(node) {
                self.visit_modifier_child(ctx, node, child);
            }
            // The whitespace of the last entry of the modifier list is actually placed outside the
            // modifier list.
            self.visit_modifier_child(ctx, node, node);
        }
    }
}

impl ModifierListSpacing {
    /// `visitModifierChild(node)`; `list` is the visited MODIFIER_LIST (the emit entity).
    fn visit_modifier_child(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        if tree.is_white_space(node) {
            return;
        }
        let Some(whitespace) = tree.next_sibling_matching(node, |s| {
            tree.is_white_space(s) && !tree.kt_next_leaf(s).is_some_and(|l| tree.is_part_of_comment(l))
        }) else {
            return;
        };
        let text = tree.node_text(whitespace);
        // A single newline after a comment is always ok and does not need further checking.
        if text.trim_matches([' ', '\t']).contains('\n') && tree.kt_prev_leaf(whitespace).is_some_and(|l| tree.is_part_of_comment(l)) {
            return;
        }
        let offset = tree.start(whitespace);
        if is_annotation(tree, node) {
            if text.contains("\n\n") {
                emit_with_fix(ctx, list, offset, "Single newline expected after annotation", || {
                    let indent = &text[text.rfind('\n').map_or(0, |i| i + 1)..];
                    vec![replace(tree, whitespace, format!("\n{indent}"))]
                });
            } else if !text.contains('\n') && text != " " {
                emit_with_fix(ctx, list, offset, "Single whitespace or newline expected after annotation", || {
                    vec![replace(tree, whitespace, " ")]
                });
            }
        } else if is_context_receiver_list(tree, node) {
            if !text.contains('\n') {
                emit_with_fix(ctx, list, offset, "Single newline expected after context receiver list", || {
                    vec![replace(tree, whitespace, self.indent_config.parent_indent_of(tree, node))]
                });
            }
        } else if text != " " {
            emit_with_fix(ctx, list, offset, "Single whitespace expected after modifier", || {
                vec![replace(tree, whitespace, " ")]
            });
        }
    }
}

fn is_annotation_element(tree: &SyntaxTree, node: Option<NodeId>) -> bool {
    node.is_some_and(|n| matches!(tree.kind(n), ANNOTATION | ANNOTATION_ENTRY))
}

fn is_annotation(tree: &SyntaxTree, node: NodeId) -> bool {
    is_annotation_element(tree, Some(node)) || (tree.kind(node) == MODIFIER_LIST && is_annotation_element(tree, tree.last_child(node)))
}

/// `CONTEXT_RECEIVER_LIST` is an alias of `CONTEXT_PARAMETER_LIST` in the Kotlin PSI.
fn is_context_receiver_list(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == CONTEXT_PARAMETER_LIST
        || (tree.kind(node) == MODIFIER_LIST && tree.last_child(node).is_some_and(|c| is_context_receiver_list(tree, c)))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ModifierListSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "ModifierListSpacing";

    /// Given a function preceded by multiple modifiers separated by multiple space then remove redundant spaces
    #[test]
    fn given_a_function_preceded_by_multiple_modifiers_separated_by_multiple_space_then_remove_re() {
        let code = r#"abstract  class Foo {
    @Throws(RuntimeException::class)
    protected  abstract  suspend  fun execute()
}"#;
        let formattedcode = r#"abstract class Foo {
    @Throws(RuntimeException::class)
    protected abstract suspend fun execute()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 9, "Single whitespace expected after modifier"),
            (3, 14, "Single whitespace expected after modifier"),
            (3, 24, "Single whitespace expected after modifier"),
            (3, 33, "Single whitespace expected after modifier"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function preceded by multiple modifiers separated by newlines then remove redundant spaces
    #[test]
    fn given_a_function_preceded_by_multiple_modifiers_separated_by_newlines_then_remove_redundan() {
        let code = r#"abstract
class Foo {
    @Throws(RuntimeException::class)
    protected
    abstract
    suspend
    fun execute()
}"#;
        let formattedcode = r#"abstract class Foo {
    @Throws(RuntimeException::class)
    protected abstract suspend fun execute()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 9, "Single whitespace expected after modifier"),
            (4, 14, "Single whitespace expected after modifier"),
            (5, 13, "Single whitespace expected after modifier"),
            (6, 12, "Single whitespace expected after modifier"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1414 - Given a function with an annotation array omn a separate line then do not reformat
    #[test]
    fn issue_1414_given_a_function_with_an_annotation_array_omn_a_separate_line_then_do_not_refor() {
        let code = r#"@Throws(RuntimeException::class)
@[One Two Three]
fun foo(): String {
    return "foo"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a modifier list followed by multiple space then remove the redundant spaces
    #[test]
    fn given_a_modifier_list_followed_by_multiple_space_then_remove_the_redundant_spaces() {
        let code = r#"fun foo(vararg  bar) = "some-result"
fun foo(
    vararg
    bar
) = "some-result""#;
        let formattedcode = r#"fun foo(vararg bar) = "some-result"
fun foo(
    vararg bar
) = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 15, "Single whitespace expected after modifier"),
            (3, 11, "Single whitespace expected after modifier"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Annotation modifiers may be followed by a newline or a space
    #[test]
    fn annotation_modifiers_may_be_followed_by_a_newline_or_a_space() {
        let code = r#"@Foo1 @Foo2
class Bar {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Annotation modifiers may not be followed by multiple spaces
    #[test]
    fn annotation_modifiers_may_not_be_followed_by_multiple_spaces() {
        let code = r#"@Foo1  @Foo2  class Bar {}"#;
        let formattedcode = r#"@Foo1 @Foo2 class Bar {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 6, "Single whitespace or newline expected after annotation"),
            (1, 13, "Single whitespace or newline expected after annotation"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Annotation modifiers may not be followed by multiple newlines
    #[test]
    fn annotation_modifiers_may_not_be_followed_by_multiple_newlines() {
        let code = r#"@Foo1

@Foo2

class Bar {}"#;
        let formattedcode = r#"@Foo1
@Foo2
class Bar {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 6, "Single newline expected after annotation"),
            (3, 6, "Single newline expected after annotation"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given annotations that correctly indented then do no emit warnings
    #[test]
    fn given_annotations_that_correctly_indented_then_do_no_emit_warnings() {
        let code = r#"@Foo1
@Foo2
class Bar {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given annotations followed by comments that correctly indented then do no emit warnings
    #[test]
    fn given_annotations_followed_by_comments_that_correctly_indented_then_do_no_emit_warnings() {
        let code = r#"@Foo1 // some-comment
@Foo2
/**
  * Some comment
  */
@Foo3
class Bar {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class with an annotated super type call entry
    #[test]
    fn given_a_class_with_an_annotated_super_type_call_entry() {
        let code = r#"class Foo(
    bar: Bar,
) : @Unused
    FooBar()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 3065 - Given a context parameter on same line as function then wrap to new line after context parameter
    #[test]
    fn issue_3065_given_a_context_parameter_on_same_line_as_function_then_wrap_to_new_line_after() {
        let code = r#"class Bar {
    context(Foo) fun foo()
    context(_: Foo) fun foo()

    context(Foooooooooooooooo<Foo, Bar>) fun fooBar()
    context(_: Foooooooooooooooo<Foo, Bar>) fun fooBar()
}"#;
        let formattedcode = r#"class Bar {
    context(Foo)
    fun foo()
    context(_: Foo)
    fun foo()

    context(Foooooooooooooooo<Foo, Bar>)
    fun fooBar()
    context(_: Foooooooooooooooo<Foo, Bar>)
    fun fooBar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 17, "Single newline expected after context receiver list"),
            (3, 20, "Single newline expected after context receiver list"),
            (5, 41, "Single newline expected after context receiver list"),
            (6, 44, "Single newline expected after context receiver list"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotation, a context parameter, and other modifiers on a single line in incorrect order
    #[test]
    fn given_an_annotation_a_context_parameter_and_other_modifiers_on_a_single_line_in_incorrect() {
        let code = r#"@Suppress("DEPRECATED") open context(_: Foo) public fun foo() {}"#;
        let formattedcode = r#"@Suppress("DEPRECATED")
context(_: Foo)
public open fun foo() {}"#;
        // The formatted code relies on the additional ModifierOrderRule and AnnotationRule;
        // only this rule's lint violation is checked.
        let _ = formattedcode;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 45, "Single newline expected after context receiver list")]);
    }
}
