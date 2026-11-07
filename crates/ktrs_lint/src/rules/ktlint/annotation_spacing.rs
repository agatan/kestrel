//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/AnnotationSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper AnnotationSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, insert_at, remove, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AnnotationSpacing",
            rule_set: RULE_SET,
            description: "There should not be empty lines between an annotation and the object that it's annotating",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(AnnotationSpacing { meta: meta.clone() }),
    }
}

const ERROR_MESSAGE: &str = "Annotations should occur immediately before the annotated construct";

struct AnnotationSpacing {
    meta: RuleMeta,
}

impl Rule for AnnotationSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        // ktlint also visits FILE_ANNOTATION_LIST, but never emits for it.
        for &node in ctx.nodes(MODIFIER_LIST) {
            visit(ctx, node);
        }
    }
}

fn visit(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let mut annotation_count = 0;
    let mut last_annotation = None;
    for c in tree.children(node) {
        if tree.kind(c) == ANNOTATION_ENTRY {
            annotation_count += 1;
            last_annotation = Some(c);
        }
    }
    let Some(last_annotation) = last_annotation else {
        return;
    };

    // Join the nodes that immediately follow the annotations (whitespace), then add the final
    // whitespace following the modifier list (a newline separating the annotations from the
    // annotated construct is a sibling of the modifier list).
    let has_multiple_newlines = tree
        .children(node)
        .filter(|c| tree.kind(*c) == ANNOTATION_ENTRY)
        .map(|a| tree.next_sibling(a))
        .chain(std::iter::once(tree.next_sibling(node)))
        .flatten()
        .filter(|n| tree.is_white_space(*n))
        .take(annotation_count)
        .any(|w| contains_multiple_newlines(tree, w));

    let next = next_sibling_with_at_least_one_of(
        tree,
        node,
        |it| {
            !tree.is_white_space(it)
                && tree.text_len(it) > 0
                && !tree.is_part_of(it, FILE_ANNOTATION_LIST)
                && !is_comment_on_same_line_as_prev_leaf(tree, it)
        },
        |it| {
            // Disallow multiple white spaces as well as comments
            if tree.is_white_space(it) {
                let s = tree.node_text(it);
                // Ensure at least one occurrence of two line breaks
                s.find('\n') != s.rfind('\n')
            } else {
                tree.is_part_of_comment(it) && !is_comment_on_same_line_as_prev_leaf(tree, it)
            }
        },
    );
    if let Some(next) = next {
        if tree.is_part_of_comment(next) {
            emit_with_fix(ctx, node, tree.end(node), ERROR_MESSAGE, || move_annotations_after_comment(tree, node, next));
        }
    }
    if has_multiple_newlines {
        emit_with_fix(ctx, node, tree.end(node), ERROR_MESSAGE, || remove_line_breaks(tree, node, last_annotation));
    }
}

fn contains_multiple_newlines(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.node_text(node).matches('\n').count() > 1
}

fn next_sibling_with_at_least_one_of(
    tree: &SyntaxTree,
    node: NodeId,
    p: impl Fn(NodeId) -> bool,
    needs_to_occur: impl Fn(NodeId) -> bool,
) -> Option<NodeId> {
    let mut cur = tree.next_sibling(node);
    let mut occurrence_count = 0;
    while let Some(n) = cur {
        if needs_to_occur(n) {
            occurrence_count += 1;
        }
        if p(n) {
            return (occurrence_count > 0).then_some(n);
        }
        cur = tree.next_sibling(n);
    }
    None
}

fn is_comment_on_same_line_as_prev_leaf(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.is_part_of_comment(node)
        && !tree.leaves_before(node).take_while(|l| tree.is_white_space(*l)).any(|l| tree.text_contains(l, '\n'))
}

/// Autocorrect for an annotation separated from the annotated construct by a comment: the
/// annotations (and an EOL comment on their line) are moved behind the comment.
fn move_annotations_after_comment(tree: &SyntaxTree, node: NodeId, next: NodeId) -> Vec<Edit> {
    let mut edits = Vec::new();
    let eol_comment = tree.next_sibling_matching(node, |s| is_comment_on_same_line_as_prev_leaf(tree, s));
    match eol_comment {
        Some(c) => {
            if let Some(w) = tree.prev_sibling_matching(c, |s| tree.is_white_space(s)) {
                edits.push(remove(tree, w));
            }
            if let Some(w) = tree.next_sibling_matching(c, |s| tree.is_white_space(s)) {
                edits.push(remove(tree, w));
            }
            edits.push(remove(tree, c));
        }
        None => {
            if let Some(w) = tree.next_sibling_matching(node, |s| tree.is_white_space(s)) {
                edits.push(remove(tree, w));
            }
        }
    }
    edits.push(remove(tree, node));
    // `addChild(node, beforeAnchor)` with a null anchor appends to the parent.
    let anchor_offset = match tree.next_code_sibling(next) {
        Some(a) => tree.start(a),
        None => match tree.parent(next) {
            Some(p) => tree.end(p),
            None => return Vec::new(),
        },
    };
    let mut inserted = tree.node_text(node).to_owned();
    if let Some(c) = eol_comment {
        inserted.push(' ');
        inserted.push_str(tree.node_text(c));
    }
    inserted.push('\n');
    edits.push(insert_at(anchor_offset, inserted));
    edits
}

/// `rawReplaceExtraLineBreaks`: keep the first line break only.
fn without_extra_line_breaks(text: &str) -> String {
    match text.find('\n') {
        Some(i) => {
            let mut s = text[..=i].to_owned();
            s.extend(text[i + 1..].chars().filter(|c| *c != '\n'));
            s
        }
        None => text.to_owned(),
    }
}

/// `removeIntraLineBreaks(node, lastAnnotation)` followed by `removeExtraLineBreaks(node)`.
fn remove_line_breaks(tree: &SyntaxTree, node: NodeId, last_annotation: NodeId) -> Vec<Edit> {
    let last_annotation_text = tree.node_text(last_annotation);
    let mut edits: Vec<Edit> = Vec::new();
    let push = |w: NodeId, edits: &mut Vec<Edit>| {
        if !edits.iter().any(|e| e.start == tree.start(w)) {
            edits.push(replace(tree, w, without_extra_line_breaks(tree.node_text(w))));
        }
    };
    let mut from = node;
    loop {
        let next_leaf = tree.kt_next_leaf(from);
        if tree.is_white_space(from) && contains_multiple_newlines(tree, from) {
            push(from, &mut edits);
        }
        match next_leaf {
            Some(l) if !last_annotation_text.ends_with(tree.node_text(l)) => from = l,
            _ => break,
        }
    }
    if let Some(w) = tree.next_sibling_matching(node, |s| tree.is_white_space_with_newline(s)) {
        push(w, &mut edits);
    }
    edits
}


#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/AnnotationSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "AnnotationSpacing";

    /// Given an annotation on the line above the annotated object
    #[test]
    fn given_an_annotation_on_the_line_above_the_annotated_object() {
        let code = r#"@JvmField
fun foo() {}
"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a blank line between an annotation and the annotated object
    #[test]
    fn given_a_blank_line_between_an_annotation_and_the_annotated_object() {
        let code = r#"@JvmField

fun foo() {}"#;
        let formattedcode = r#"@JvmField
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Given multiple blank lines between an annotation and the annotated object
    #[test]
    fn given_multiple_blank_lines_between_an_annotation_and_the_annotated_object() {
        let code = r#"@JvmField


fun foo() {}"#;
        let formattedcode = r#"@JvmField
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 10, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotation on the same line as the annotated construct is not wrapped
    #[test]
    fn given_an_annotation_on_the_same_line_as_the_annotated_construct_is_not_wrapped() {
        let code = r#"@JvmField fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a blank line between multiple annotations on same line and the annotated object
    #[test]
    fn given_a_blank_line_between_multiple_annotations_on_same_line_and_the_annotated_object() {
        let code = r#"@JvmField @JvmStatic

fun foo() = Unit"#;
        let formattedcode = r#"@JvmField @JvmStatic
fun foo() = Unit"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 21, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a blank line between multiple annotations on distinct lines and the annotated object
    #[test]
    fn given_a_blank_line_between_multiple_annotations_on_distinct_lines_and_the_annotated_object() {
        let code = r#"@JvmField
@JvmStatic

fun foo() = Unit"#;
        let formattedcode = r#"@JvmField
@JvmStatic
fun foo() = Unit"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 11, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a blank line between annotations
    #[test]
    fn given_a_blank_line_between_annotations() {
        let code = r#"@JvmField

@JvmStatic
fun foo() = Unit"#;
        let formattedcode = r#"@JvmField
@JvmStatic
fun foo() = Unit"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 11, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a blank line between an annotation and the last annotation which is on the same line as the annotated construct
    #[test]
    fn given_a_blank_line_between_an_annotation_and_the_last_annotation_which_is_on_the_same_line() {
        let code = r#"@JvmField

@JvmStatic fun foo() = Unit"#;
        let formattedcode = r#"@JvmField
@JvmStatic fun foo() = Unit"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 11, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1087 - Given a block comment between an annotation and the annotated construct
    #[test]
    fn issue_1087_given_a_block_comment_between_an_annotation_and_the_annotated_construct() {
        let code = r#"@Suppress("DEPRECATION") @Hello
/**
 * block comment
 */
class Foo {
}"#;
        let formattedcode = r#"/**
 * block comment
 */
@Suppress("DEPRECATION") @Hello
class Foo {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 32, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1087 - Given an EOL comment between an annotation and the annotated construct
    #[test]
    fn issue_1087_given_an_eol_comment_between_an_annotation_and_the_annotated_construct() {
        let code = r#"@Suppress("DEPRECATION") @Hello
// hello
class Foo {
}"#;
        let formattedcode = r#"// hello
@Suppress("DEPRECATION") @Hello
class Foo {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 32, "Annotations should occur immediately before the annotated construct")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotation preceded by multiple blank lines
    #[test]
    fn given_an_annotation_preceded_by_multiple_blank_lines() {
        let code = r#"

@Suppress("DEPRECATION")
val foo = "foo""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1168 - Given an EOL comment on line above the annotation
    #[test]
    fn issue_1168_given_an_eol_comment_on_line_above_the_annotation() {
        let code = r#"// comment
@SuppressWarnings
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1168 - Given an EOL comment on same line as the annotation
    #[test]
    fn issue_1168_given_an_eol_comment_on_same_line_as_the_annotation() {
        let code = r#"@SuppressWarnings // comment
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1168 - Given a block comment above the annotation
    #[test]
    fn issue_1168_given_a_block_comment_above_the_annotation() {
        let code = r#"/* comment */
@SuppressWarnings
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1168 - Given a block comment on same line as the annotation
    #[test]
    fn issue_1168_given_a_block_comment_on_same_line_as_the_annotation() {
        let code = r#"@SuppressWarnings /* comment */
fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
