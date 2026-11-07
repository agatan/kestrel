//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingBetweenDeclarationsWithAnnotationsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingBetweenDeclarationsWithAnnotations.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::DECLARATION_TYPES;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingBetweenDeclarationsWithAnnotations",
            rule_set: RULE_SET,
            description: "Declarations and declarations with annotations should have an empty space between.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingBetweenDeclarationsWithAnnotations { meta: meta.clone() }),
    }
}

/// `treePrev` in O(depth) using the preorder layout: the node before `id` is either its parent
/// (no previous sibling) or the last descendant of the previous sibling. `nav.rs`
/// `prev_sibling` is linear in the number of preceding siblings.
pub(super) fn prev_sibling_fast(tree: &SyntaxTree, id: NodeId) -> Option<NodeId> {
    let parent = tree.parent(id)?;
    let mut cur = NodeId(id.0.checked_sub(1)?);
    if cur == parent {
        return None;
    }
    while let Some(p) = tree.parent(cur) {
        if p == parent {
            return Some(cur);
        }
        cur = p;
    }
    None
}

/// `prevCodeSibling20` based on [`prev_sibling_fast`].
pub(super) fn prev_code_sibling_fast(tree: &SyntaxTree, id: NodeId) -> Option<NodeId> {
    let mut cur = prev_sibling_fast(tree, id);
    while let Some(c) = cur {
        if tree.is_code(c) {
            return Some(c);
        }
        cur = prev_sibling_fast(tree, c);
    }
    None
}

struct SpacingBetweenDeclarationsWithAnnotations {
    meta: RuleMeta,
}

impl Rule for SpacingBetweenDeclarationsWithAnnotations {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &kind in DECLARATION_TYPES.iter().chain(&[PROPERTY_ACCESSOR]) {
            for &node in ctx.nodes(kind) {
                if is_annotated(tree, node) {
                    visit_declaration(ctx, node);
                }
            }
        }
    }
}

fn is_declaration_or_property_accessor(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.is_declaration(node) || tree.kind(node) == PROPERTY_ACCESSOR
}

fn visit_declaration(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let Some(prev_declaration) = prev_code_sibling_fast(tree, node) else {
        return;
    };
    if !is_declaration_or_property_accessor(tree, prev_declaration) || !has_no_blank_line_between_declarations(tree, node, prev_declaration)
    {
        return;
    }
    // `node.prevCodeLeaf?.nextLeaf { it.isWhiteSpace20 }!!`: ktlint would throw when there is no
    // whitespace; nothing is reported in that case here.
    let Some(prev_leaf) = tree.kt_prev_code_leaf(node).and_then(|l| tree.kt_next_leaf_matching(l, |n| tree.is_white_space(n))) else {
        return;
    };
    emit_with_fix(
        ctx,
        node,
        tree.start(prev_leaf) + 1,
        "Declarations and declarations with annotations should have an empty space between.",
        || vec![replace(tree, prev_leaf, format!("\n{}", tree.kt_indent(node)))],
    );
}

fn is_annotated(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.find_child(node, MODIFIER_LIST).is_some_and(|ml| tree.children(ml).any(|c| tree.kind(c) == ANNOTATION_ENTRY))
}

fn has_no_blank_line_between_declarations(tree: &SyntaxTree, node: NodeId, prev_declaration: NodeId) -> bool {
    !tree
        .leaves_before(node)
        .take_while(|l| !tree.is_code(*l))
        .take_while(|l| *l != prev_declaration)
        .any(|l| tree.is_white_space(l) && tree.node_text(l).matches('\n').count() > 1)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingBetweenDeclarationsWithAnnotationsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingBetweenDeclarationsWithAnnotations";

    /// Given an annotation at top of file should do nothing
    #[test]
    fn given_an_annotation_at_top_of_file_should_do_nothing() {
        let code = r#"@Foo
fun a()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given multiple annotations should do nothing
    #[test]
    fn given_multiple_annotations_should_do_nothing() {
        let code = r#"@Foo
@Bar
fun a()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a comment on line above annotation should do nothing
    #[test]
    fn given_a_comment_on_line_above_annotation_should_do_nothing() {
        let code = r#"// some comment
@Foo
fun a()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given no blank line before declaration with annotation
    #[test]
    fn given_no_blank_line_before_declaration_with_annotation() {
        let code = r#"fun a()
@Foo
fun b()"#;
        let formattedcode = r#"fun a()

@Foo
fun b()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }

    /// Given no blank line before declaration with multiple annotations
    #[test]
    fn given_no_blank_line_before_declaration_with_multiple_annotations() {
        let code = r#"fun a()
@Foo
@Bar
fun b()"#;
        let formattedcode = r#"fun a()

@Foo
@Bar
fun b()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 971 - Given an annotated primary class constructor without blank line above the annotation
    #[test]
    fn issue_971_given_an_annotated_primary_class_constructor_without_blank_line_above_the_annota() {
        let code = r#"annotation class E

private class A
@E
constructor(a: Int)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 971 - Given an annotated function parameter without blank line above
    #[test]
    fn issue_971_given_an_annotated_function_parameter_without_blank_line_above() {
        let code = r#"annotation class E

fun foo(
    a: String,
    @E
    b: String
) = 1"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 971 - missing space before member function
    #[test]
    fn issue_971_missing_space_before_member_function() {
        let code = r#"annotation class E

class C {
    fun foo() = 1
    @E
    fun bar() = 2
}"#;
        let formattedcode = r#"annotation class E

class C {
    fun foo() = 1

    @E
    fun bar() = 2
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotated function preceded by multiple blank lines
    #[test]
    fn given_an_annotated_function_preceded_by_multiple_blank_lines() {
        let code = r#"annotation class E
class C {
    fun foo() = 1


    @E
    fun bar() = 2
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1126 - Given a comment on line above annotated class member should do nothing
    #[test]
    fn issue_1126_given_a_comment_on_line_above_annotated_class_member_should_do_nothing() {
        let code = r#"annotation class E
class C {
    fun foo() = 1

    // Hello
    @E
    fun bar() = 2
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1126 - Given a comment on line above annotated variable in function should do nothing
    #[test]
    fn issue_1126_given_a_comment_on_line_above_annotated_variable_in_function_should_do_nothing() {
        let code = r#"fun foo() {
    val a = 1

    // hello
    @Foo
    val b = 2
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1281 - No blank line is required between comment and an annotated declaration when previous declaration ends with a comment
    #[test]
    fn issue_1281_no_blank_line_is_required_between_comment_and_an_annotated_declaration_when_pre() {
        let code = r#"class KotlinPluginTest {
    // tag::setUp[]
    @BeforeEach
    fun setUp() {
    }
    // end::setUp[]

    // tag::testQuery[]
    @Test
        fun testFindById() {
    }
    // end::testQuery[]
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1802 - Given a declaration followed by multiple kdocs and an annotated declaration
    #[test]
    fn issue_1802_given_a_declaration_followed_by_multiple_kdocs_and_an_annotated_declaration() {
        let code = r#"public var foo = "foo"

/**
 * Kdoc1
 */
/** Kdoc2 */
@Bar
public var bar = "bar""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2416 - Given a declaration followed by an EOL comment and other annotated declaration
    #[test]
    fn issue_2416_given_a_declaration_followed_by_an_eol_comment_and_other_annotated_declaration() {
        let code = r#"fun foobar() {
    val bar = "bar"
    // Some comment
    @Suppress("unused")
    val foo  = "foo"
}"#;
        let formattedcode = r#"fun foobar() {
    val bar = "bar"

    // Some comment
    @Suppress("unused")
    val foo  = "foo"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2416 - Given a declaration followed by a block comment and other annotated declaration
    #[test]
    fn issue_2416_given_a_declaration_followed_by_a_block_comment_and_other_annotated_declaration() {
        let code = r#"fun foobar() {
    val bar = "bar"
    /*
     * Some comment
     */
    @Suppress("unused")
    val foo  = "foo"
}"#;
        let formattedcode = r#"fun foobar() {
    val bar = "bar"

    /*
     * Some comment
     */
    @Suppress("unused")
    val foo  = "foo"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2416 - Given a declaration followed by a KDoc and other annotated declaration
    #[test]
    fn issue_2416_given_a_declaration_followed_by_a_kdoc_and_other_annotated_declaration() {
        let code = r#"fun foobar() {
    val bar = "bar"
    /**
     * Some comment
     */
    @Suppress("unused")
    val foo  = "foo"
}"#;
        let formattedcode = r#"fun foobar() {
    val bar = "bar"

    /**
     * Some comment
     */
    @Suppress("unused")
    val foo  = "foo"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2901 - Given a variable with property accessors not separated by a blank line, and the second accessor is annotated then add a blank in between
    #[test]
    fn issue_2901_given_a_variable_with_property_accessors_not_separated_by_a_blank_line_and_the() {
        let code = r#"public var foo: Boolean
    get() = false
    @Foo
    set(value) {
        foo = value
    }"#;
        let formattedcode = r#"public var foo: Boolean
    get() = false

    @Foo
    set(value) {
        foo = value
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 1, "Declarations and declarations with annotations should have an empty space between.")]);
        t.assert_formatted(formattedcode);
    }
}
