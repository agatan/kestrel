//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BlankLineBeforeDeclarationRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper BlankLineBeforeDeclaration.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, upsert_whitespace_before, RULE_SET};
use super::spacing_between_declarations_with_annotations::prev_code_sibling_fast;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BlankLineBeforeDeclaration",
            rule_set: RULE_SET,
            description: "A blank line is required before any class or function declaration, and before any list of top level or class properties.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(BlankLineBeforeDeclaration { meta: meta.clone() }),
    }
}

struct BlankLineBeforeDeclaration {
    meta: RuleMeta,
}

impl Rule for BlankLineBeforeDeclaration {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        // PROPERTY_ACCESSOR is visited by ktlint as well, but is not a declaration and therefore
        // never reported.
        for kind in [CLASS, CLASS_INITIALIZER, FUN, OBJECT_DECLARATION, PROPERTY] {
            for &node in ctx.nodes(kind) {
                visit_declaration(ctx, node);
            }
        }
    }
}

fn visit_declaration(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let kind = tree.kind(node);
    let parent_kind = tree.parent(node).map(|p| tree.kind(p));
    if is_first_code_sibling_in(tree, node, CLASS_BODY) {
        // No blank line between class signature and first declaration in class body.
        return;
    }
    if is_first_code_sibling_in(tree, node, BLOCK) {
        // No blank line between opening brace of block and first code sibling.
        return;
    }
    if is_first_code_sibling_in_body_of_function_literal(tree, node) {
        // No blank line between opening brace of function literal and declaration as first code
        // sibling.
        return;
    }
    let prev_code_sibling = prev_code_sibling_fast(tree, node);
    if is_consecutive_property(tree, node, prev_code_sibling) {
        // Allow consecutive properties.
        return;
    }
    if property_related(tree, node) && parent_kind == Some(BLOCK) {
        // `isLocalProperty`
        return;
    }
    if kind == PROPERTY && parent_kind == Some(WHEN) {
        // Allow `when(val foo = foo()) { ... }`.
        return;
    }
    if kind == FUN && prev_code_sibling.is_some_and(|p| matches!(tree.kind(p), EQ | RETURN_KEYWORD)) {
        // Allow an anonymous function as expression body or return value.
        return;
    }
    if kind == FUN && parent_kind == Some(VALUE_ARGUMENT) {
        // Allow `val foo1 = foo2(fun() = 42)`.
        return;
    }
    if kind == OBJECT_DECLARATION && parent_kind == Some(OBJECT_LITERAL) {
        // Allow object literals.
        return;
    }
    if !tree.is_declaration(node) {
        return;
    }
    // `prevLeaf.isBlankLine()`: no previous leaf, or one starting with a blank line.
    if tree.kt_prev_leaf(node).is_none_or(|p| tree.node_text(p).starts_with("\n\n")) {
        return;
    }
    emit_with_fix(ctx, node, tree.start(node), "Expected a blank line for this declaration", || {
        vec![upsert_whitespace_before(tree, node, format!("\n{}", tree.kt_indent(node)))]
    });
}

/// `isFirstCodeSiblingInClassBody` / `isFirstCodeSiblingInBlock`.
fn is_first_code_sibling_in(tree: &SyntaxTree, node: NodeId, parent_kind: SyntaxKind) -> bool {
    tree.parent(node)
        .filter(|p| tree.kind(*p) == parent_kind)
        .and_then(|p| tree.find_child(p, LBRACE))
        .and_then(|l| tree.next_code_sibling(l))
        == Some(node)
}

/// `isFirstCodeSiblingInBodyOfFunctionLiteral`. ktlint's `children20.firstOrNull { isCode }`
/// tests the visited node (the extension receiver), not the child, so this is the first child of
/// the block.
fn is_first_code_sibling_in_body_of_function_literal(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node)
        .filter(|p| tree.kind(*p) == BLOCK)
        .and_then(|p| tree.parent(p))
        .filter(|fl| tree.kind(*fl) == FUNCTION_LITERAL)
        .and_then(|fl| tree.find_child(fl, BLOCK))
        .and_then(|b| tree.first_child(b))
        == Some(node)
}

fn is_consecutive_property(tree: &SyntaxTree, node: NodeId, prev_code_sibling: Option<NodeId>) -> bool {
    property_related(tree, node)
        && prev_code_sibling.is_some_and(|p| property_related(tree, p) || tree.parent(p).is_some_and(|pp| property_related(tree, pp)))
}

fn property_related(tree: &SyntaxTree, node: NodeId) -> bool {
    matches!(tree.kind(node), PROPERTY | PROPERTY_ACCESSOR)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BlankLineBeforeDeclarationRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "BlankLineBeforeDeclaration";

    /// Given some consecutive classes not separated by a blank line then insert a blank line in between
    #[test]
    fn given_some_consecutive_classes_not_separated_by_a_blank_line_then_insert_a_blank_line_in_b() {
        let code = r#"class Foo
class Bar"#;
        let formattedcode = r#"class Foo

class Bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive classes separated with an annotation before the second class then insert a blank line before the annotation
    #[test]
    fn given_some_consecutive_classes_separated_with_an_annotation_before_the_second_class_then_i() {
        let code = r#"class Foo
@FooBar
class Bar"#;
        let formattedcode = r#"class Foo

@FooBar
class Bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive classes separated with a kdoc before the second class then insert a blank line before the kdoc
    #[test]
    fn given_some_consecutive_classes_separated_with_a_kdoc_before_the_second_class_then_insert_a() {
        let code = r#"class Foo
/**
 * Some KDOC
 */
class Bar"#;
        let formattedcode = r#"class Foo

/**
 * Some KDOC
 */
class Bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive classes separated with a block comment before the second class then insert a blank line before the kdoc
    #[test]
    fn given_some_consecutive_classes_separated_with_a_block_comment_before_the_second_class_then() {
        let code = r#"class Foo
/*
 * Some comment
 */
class Bar"#;
        let formattedcode = r#"class Foo

/*
 * Some comment
 */
class Bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive classes separated with EOL comments before the second class then insert a blank line before the EOL-comments
    #[test]
    fn given_some_consecutive_classes_separated_with_eol_comments_before_the_second_class_then_in() {
        let code = r#"class Foo
// Some comment 1
// Some comment 2
class Bar"#;
        let formattedcode = r#"class Foo

// Some comment 1
// Some comment 2
class Bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive functions not separated by a blank line then insert a blank line in between
    #[test]
    fn given_some_consecutive_functions_not_separated_by_a_blank_line_then_insert_a_blank_line_in() {
        let code = r#"fun foo() {}
fun bar() {}"#;
        let formattedcode = r#"fun foo() {}

fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive functions separated with an annotation before the second function then insert a blank line before the annotation
    #[test]
    fn given_some_consecutive_functions_separated_with_an_annotation_before_the_second_function_t() {
        let code = r#"fun foo() {}
@FooBar
fun bar() {}"#;
        let formattedcode = r#"fun foo() {}

@FooBar
fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive functions separated with a kdoc before the second function then insert a blank line before the annotation
    #[test]
    fn given_some_consecutive_functions_separated_with_a_kdoc_before_the_second_function_then_ins() {
        let code = r#"fun foo() {}
/**
 * Some KDOC
 */
fun bar() {}"#;
        let formattedcode = r#"fun foo() {}

/**
 * Some KDOC
 */
fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive functions separated with a block comment before the second function then insert a blank line before the annotation
    #[test]
    fn given_some_consecutive_functions_separated_with_a_block_comment_before_the_second_function() {
        let code = r#"fun foo() {}
/*
 * Some KDOC
 */
fun bar() {}"#;
        let formattedcode = r#"fun foo() {}

/*
 * Some KDOC
 */
fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some consecutive functions separated with EOL comments before the second function then insert a blank line before the annotation
    #[test]
    fn given_some_consecutive_functions_separated_with_eol_comments_before_the_second_function_th() {
        let code = r#"fun foo() {}
// Some comment 1
// Some comment 2
fun bar() {}"#;
        let formattedcode = r#"fun foo() {}

// Some comment 1
// Some comment 2
fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a kotlin script with some consecutive functions separated with EOL comments before the second function then insert a blank line before the annotation
    #[test]
    fn given_a_kotlin_script_with_some_consecutive_functions_separated_with_eol_comments_before_t() {
        let code = r#"tasks.withType<KotlinCompile>().configureEach {}

// Some comment 1
// Some comment 2
tasks.withType<JavaCompile>().configureEach {}"#;
        let t = lint(ID, code).script();
        t.assert_no_violations();
    }

    /// Given some nested declaration > Given a class as first code sibling inside a class body then do not insert a blank line between the class signature and this function
    #[test]
    fn given_some_nested_declaration_given_a_class_as_first_code_sibling_inside_a_class_body_then() {
        let code = r#"class Foo {
    class Bar
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some nested declaration > Given a function as first code sibling inside a class body then do not insert a blank line between the class signature and this function
    #[test]
    fn given_some_nested_declaration_given_a_function_as_first_code_sibling_inside_a_class_body_t() {
        let code = r#"class Foo {
    fun bar() {}
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some nested declaration > Given a class as first code sibling inside a function body then do not insert a blank line between the class signature and this function
    #[test]
    fn given_some_nested_declaration_given_a_class_as_first_code_sibling_inside_a_function_body_t() {
        let code = r#"fun foo() {
    class Bar
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some nested declaration > Given a function as first code sibling inside a function body then do not insert a blank line between the class signature and this function
    #[test]
    fn given_some_nested_declaration_given_a_function_as_first_code_sibling_inside_a_function_bod() {
        let code = r#"fun foo() {
    fun bar() {}
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some nested declaration > Given a function as first code sibling inside a function literal without parameters then do not insert a blank line the declaration
    #[test]
    fn given_some_nested_declaration_given_a_function_as_first_code_sibling_inside_a_function_lit() {
        let code = r#"val foo = {
    fun bar() {}

    bar()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some nested declaration > Given a function as first code sibling inside a function literal with parameters then do not insert a blank line the declaration
    #[test]
    fn given_some_nested_declaration_given_a_function_as_first_code_sibling_inside_a_function_lit_2() {
        let code = r#"val foo = { _ ->
    fun bar() {}

    bar()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some consecutive properties not separated by a blank line then do not insert a blank line in between
    #[test]
    fn given_some_consecutive_properties_not_separated_by_a_blank_line_then_do_not_insert_a_blank() {
        let code = r#"val foo1 = "foo1"
val foo2: String
    get() = "foo2"
var foo3: String = "foo3"
    set(value) {
        field = value.repeat(2)
    }
var foo4 = "foo4"
var foo5: String by Delegate()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function containing a property declaration after a statement then do not insert a blank line before the declaration
    #[test]
    fn given_a_function_containing_a_property_declaration_after_a_statement_then_do_not_insert_a() {
        let code = r#"fun foo() {
    bar()
    val bar = "bar"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some consecutive declarations
    #[test]
    fn given_some_consecutive_declarations() {
        let code = r#"const val foo1 = "foo1"
class FooBar {
    val foo2 = "foo2"
    val foo3 = "foo3"
    fun bar1() {
       val foo4 = "foo4"
       val foo5 = "foo5"
    }
    fun bar2() = "bar"
    val foo6 = "foo3"
    val foo7 = "foo4"
    enum class Foo {}
}"#;
        let formattedcode = r#"const val foo1 = "foo1"

class FooBar {
    val foo2 = "foo2"
    val foo3 = "foo3"

    fun bar1() {
       val foo4 = "foo4"
       val foo5 = "foo5"
    }

    fun bar2() = "bar"

    val foo6 = "foo3"
    val foo7 = "foo4"

    enum class Foo {}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 1, "Expected a blank line for this declaration"),
            (5, 5, "Expected a blank line for this declaration"),
            (9, 5, "Expected a blank line for this declaration"),
            (10, 5, "Expected a blank line for this declaration"),
            (12, 5, "Expected a blank line for this declaration"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class followed by EOL comment followed by a class
    #[test]
    fn given_a_class_followed_by_eol_comment_followed_by_a_class() {
        let code = r#"class Foo
// Some comment

class Bar"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a when statement with a property declaration
    #[test]
    fn given_a_when_statement_with_a_property_declaration() {
        let code = r#"val foo =
    when (val foobar = FooBar()) {
        is Bar -> foobar.bar()
        is Foo -> foobar.foo()
        else -> foobar
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class with a class initializer after another declaration
    #[test]
    fn given_a_class_with_a_class_initializer_after_another_declaration() {
        let code = r#"class Foo {
    val foo = "foo"
    init {
        // do something
    }
}"#;
        let formattedcode = r#"class Foo {
    val foo = "foo"

    init {
        // do something
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 5, "Expected a blank line for this declaration")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2260 - Given an anonymous function as right hand side in an assignment
    #[test]
    fn issue_2260_given_an_anonymous_function_as_right_hand_side_in_an_assignment() {
        let code = r#"val foo =
    fun(): String {
        return "foo"
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2284 - Given an object declaration wrapped in object literal
    #[test]
    fn issue_2284_given_an_object_declaration_wrapped_in_object_literal() {
        let code = r#"fun foo() =
    object : Foo() {
        // some declarations
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2521 - Given a function returning a function in a block body
    #[test]
    fn issue_2521_given_a_function_returning_a_function_in_a_block_body() {
        let code = r#"fun foo(bar: Int): (Int) -> Int {
    return fun(baz: Int): Int {
        return bar + baz
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2694 - Given a call expression with an anonymous function as argument
    #[test]
    fn issue_2694_given_a_call_expression_with_an_anonymous_function_as_argument() {
        let code = r#"val foo1 =
    foo(
        fun() = 42,
    )

val foo2 = foo(fun() = 42)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
