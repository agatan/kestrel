//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundColonRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundColon.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, insert_at, remove, replace, upsert_whitespace_after, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundColon",
            rule_set: RULE_SET,
            description: "Reports spaces around colons",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(SpacingAroundColon { meta: meta.clone(), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct SpacingAroundColon {
    meta: RuleMeta,
    /// detekt-formatting 1.23.8 wraps ktlint 0.50.0, whose rule skips colons in annotations
    /// (`if (node.isPartOf(ANNOTATION) || node.isPartOf(ANNOTATION_ENTRY)) return`, ktlint
    /// issue 2093).
    detekt1: bool,
}

/// `spacingBefore`.
fn spacing_before(tree: &SyntaxTree, node: NodeId) -> bool {
    let parent = tree.parent(node);
    match parent.map(|p| tree.kind(p)) {
        // class A : B, object : B, constructor : this/super, where T : S
        Some(CLASS | OBJECT_DECLARATION | SECONDARY_CONSTRUCTOR | TYPE_CONSTRAINT) => true,
        _ => parent.and_then(|p| tree.parent(p)).is_some_and(|gp| tree.kind(gp) == TYPE_PARAMETER_LIST),
    }
}

/// `spacingAfter`.
fn spacing_after(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).is_some_and(|p| matches!(tree.kind(p), ANNOTATION | ANNOTATION_ENTRY))
}

/// Text edits equivalent to the AST moves of ktlint's autocorrect of an unexpected newline
/// before the colon.
fn newline_before_fix(tree: &SyntaxTree, node: NodeId, prev_leaf: NodeId) -> Vec<Edit> {
    let text = tree.text();
    // `node.siblings(forward = false).takeWhile { !it.isCode }`: the non-code siblings directly
    // before the colon form one contiguous text range.
    let parent = tree.parent(node);
    let mut first_non_code = None;
    if let Some(p) = parent {
        for c in tree.children(p) {
            if c == node {
                break;
            }
            if tree.is_code(c) {
                first_non_code = None;
            } else if first_non_code.is_none() {
                first_non_code = Some(c);
            }
        }
    }
    let moved_start = first_non_code.map(|f| tree.start(f));
    let parent_kind = parent.map(|p| tree.kind(p));
    if matches!(parent_kind, Some(PROPERTY | FUN)) {
        // ktlint throws on an empty sibling list here; nothing can be moved.
        let Some(moved_start) = moved_start else { return Vec::new() };
        let moved = &text[moved_start as usize..tree.start(node) as usize];
        let mut edits = Vec::new();
        let mut remove_moved = false;
        let next_siblings = || std::iter::successors(tree.next_sibling(node), |s| tree.next_sibling(*s));
        // Move the non-code elements after the `=` of a body expression / initializer.
        if let Some(next_sibling) = next_siblings().find(|s| tree.kind(*s) == EQ).and_then(|eq| tree.next_sibling(eq)) {
            remove_moved = true;
            if tree.is_white_space(next_sibling) {
                edits.push(replace(tree, next_sibling, moved));
            } else {
                edits.push(insert_at(tree.start(next_sibling), moved));
            }
        }
        // Move the non-code elements into the start of a block body; a leading whitespace is kept
        // (ktlint discards the result of `drop(1)`), a trailing newline is dropped.
        if let Some(block) = next_siblings().find(|s| tree.kind(*s) == BLOCK) {
            remove_moved = true;
            let mut end = tree.start(node);
            if tree.is_white_space_with_newline(prev_leaf) && tree.end(prev_leaf) == end {
                end = tree.start(prev_leaf);
            }
            let lbrace = tree.first_child(block).map_or(tree.start(block), |c| tree.end(c));
            if moved_start < end {
                edits.push(insert_at(lbrace, &text[moved_start as usize..end as usize]));
            }
        }
        if remove_moved {
            edits.push(Edit { start: moved_start, end: tree.start(node), replacement: String::new() });
        }
        edits
    } else if tree.kt_prev_leaf(prev_leaf).is_some_and(|l| tree.is_part_of_comment(l)) {
        let Some(moved_start) = moved_start else { return Vec::new() };
        let moved = &text[moved_start as usize..tree.start(node) as usize];
        // In ktlint the space before the colon is added afterwards by `addMissingSpacingAround`
        // which then runs on the modified tree.
        let before = if spacing_before(tree, node) { " " } else { "" };
        let mut edits = vec![Edit { start: moved_start, end: tree.start(node), replacement: before.to_owned() }];
        match tree.kt_next_leaf(node) {
            Some(n) if tree.is_white_space(n) => edits.push(replace(tree, n, moved)),
            Some(n) => edits.push(insert_at(tree.start(n), moved)),
            None => edits.push(insert_at(tree.end(node), moved)),
        }
        edits
    } else {
        let ws = tree.node_text(prev_leaf);
        let first = if spacing_before(tree, node) { replace(tree, prev_leaf, " ") } else { remove(tree, prev_leaf) };
        vec![first, upsert_whitespace_after(tree, node, ws)]
    }
}

impl Rule for SpacingAroundColon {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(COLON) {
            if self.detekt1 && tree.ancestors(node).any(|a| matches!(tree.kind(a), ANNOTATION | ANNOTATION_ENTRY)) {
                continue;
            }
            // removeUnexpectedNewlineBefore
            if let Some(prev_leaf) = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space_with_newline(*p)) {
                emit_with_fix(ctx, node, tree.start(prev_leaf), "Unexpected newline before \":\"", || {
                    newline_before_fix(tree, node, prev_leaf)
                });
            }

            let spacing_before = spacing_before(tree, node);
            let spacing_after = spacing_after(tree, node);
            let prev_sibling = tree.prev_sibling(node);
            let next_sibling = tree.next_sibling(node);

            // removeUnexpectedSpacingAround
            if let Some(p) = prev_sibling.filter(|p| tree.is_white_space_without_newline(*p) && !spacing_before) {
                emit_with_fix(ctx, node, tree.start(node), "Unexpected spacing before \":\"", || vec![remove(tree, p)]);
            }
            if let Some(n) = next_sibling.filter(|n| tree.is_white_space_without_newline(*n) && spacing_after) {
                emit_with_fix(ctx, node, tree.start(node), "Unexpected spacing after \":\"", || vec![remove(tree, n)]);
            }

            // addMissingSpacingAround
            let missing_spacing_before = !prev_sibling.is_some_and(|p| tree.is_white_space(p)) && spacing_before;
            let missing_spacing_after = !next_sibling.is_some_and(|n| tree.is_white_space(n)) && !spacing_after;
            match (missing_spacing_before, missing_spacing_after) {
                (true, true) => emit_with_fix(ctx, node, tree.start(node), "Missing spacing around \":\"", || {
                    vec![upsert_whitespace_before(tree, node, " "), upsert_whitespace_after(tree, node, " ")]
                }),
                (true, false) => emit_with_fix(ctx, node, tree.start(node), "Missing spacing before \":\"", || {
                    vec![upsert_whitespace_before(tree, node, " ")]
                }),
                (false, true) => emit_with_fix(ctx, node, tree.start(node) + 1, "Missing spacing after \":\"", || {
                    vec![upsert_whitespace_after(tree, node, " ")]
                }),
                (false, false) => {}
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundColonRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundColon";

    /// Given some child class declarations
    #[test]
    fn given_some_child_class_declarations() {
        let code = r#"class A:B
class A2 : B2"#;
        let formattedcode = r#"class A : B
class A2 : B2"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 8, "Missing spacing around \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some interfaces
    #[test]
    fn given_some_interfaces() {
        let code = r#"interface D
interface C: D
interface C2 : D"#;
        let formattedcode = r#"interface D
interface C : D
interface C2 : D"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 12, "Missing spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some variable declarations inside a function
    #[test]
    fn given_some_variable_declarations_inside_a_function() {
        let code = r#"fun main() {
    var x:Boolean
    var y: Boolean
}"#;
        let formattedcode = r#"fun main() {
    var x: Boolean
    var y: Boolean
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 11, "Missing spacing after \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some object creation as parameter value in function without a space before the colon
    #[test]
    fn given_some_object_creation_as_parameter_value_in_function_without_a_space_before_the_colon() {
        let code = r#"interface Foo
fun main() {
    bar(object: Foo {})
}"#;
        let formattedcode = r#"interface Foo
fun main() {
    bar(object : Foo {})
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 15, "Missing spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some annotation use-site targets
    #[test]
    fn given_some_annotation_use_site_targets() {
        let code = r#"@file:JvmName("Foo")
@file : JvmName("Foo")
class Example(@field:Ann val foo: String, @get:Ann val bar: String)
class Example(@field : Ann val foo: String, @get : Ann val bar: String)
class Example {
    @set:[Inject VisibleForTesting]
    public var collaborator: Collaborator
    @set : [Inject VisibleForTesting]
    public var collaborator: Collaborator
}
fun @receiver:Fancy String.myExtension() { }
fun @receiver : Fancy String.myExtension() { }"#;
        let formattedcode = r#"@file:JvmName("Foo")
@file:JvmName("Foo")
class Example(@field:Ann val foo: String, @get:Ann val bar: String)
class Example(@field:Ann val foo: String, @get:Ann val bar: String)
class Example {
    @set:[Inject VisibleForTesting]
    public var collaborator: Collaborator
    @set:[Inject VisibleForTesting]
    public var collaborator: Collaborator
}
fun @receiver:Fancy String.myExtension() { }
fun @receiver:Fancy String.myExtension() { }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 7, "Unexpected spacing before \":\""),
            (2, 7, "Unexpected spacing after \":\""),
            (4, 22, "Unexpected spacing before \":\""),
            (4, 22, "Unexpected spacing after \":\""),
            (4, 50, "Unexpected spacing before \":\""),
            (4, 50, "Unexpected spacing after \":\""),
            (8, 10, "Unexpected spacing before \":\""),
            (8, 10, "Unexpected spacing after \":\""),
            (12, 15, "Unexpected spacing before \":\""),
            (12, 15, "Unexpected spacing after \":\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a double colon operator then do not add spaces
    #[test]
    fn given_a_double_colon_operator_then_do_not_add_spaces() {
        let code = r#"fun main() {
    val x = Foo::class
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// testLint4
    #[test]
    fn testlint4() {
        let code = r#"class A {
    @Deprecated("") @Throws(IOException::class, SecurityException::class)
    protected abstract fun <T> f(
        @Nullable thing: String, things: List<T>): Runnable where T : Runnable, T: Closeable
}"#;
        let formattedcode = r#"class A {
    @Deprecated("") @Throws(IOException::class, SecurityException::class)
    protected abstract fun <T> f(
        @Nullable thing: String, things: List<T>): Runnable where T : Runnable, T : Closeable
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 82, "Missing spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some classes missing spaces around the colon before the super type
    #[test]
    fn given_some_classes_missing_spaces_around_the_colon_before_the_super_type() {
        let code = r#"open class C1(string: String)
class C2(string: String):C1(string)
class C3 constructor(string: String):C1(string)
class C4:C1 {
    constructor():this("")
    constructor(param: String):super(param)

    val c1 = object:C1("foo") { }
    val c2 = C4()
}"#;
        let formattedcode = r#"open class C1(string: String)
class C2(string: String) : C1(string)
class C3 constructor(string: String) : C1(string)
class C4 : C1 {
    constructor() : this("")
    constructor(param: String) : super(param)

    val c1 = object : C1("foo") { }
    val c2 = C4()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 25, "Missing spacing around \":\""),
            (3, 37, "Missing spacing around \":\""),
            (4, 9, "Missing spacing around \":\""),
            (5, 18, "Missing spacing around \":\""),
            (6, 31, "Missing spacing around \":\""),
            (8, 20, "Missing spacing around \":\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type constraint missing a space before the colon
    #[test]
    fn given_a_type_constraint_missing_a_space_before_the_colon() {
        let code = r#"fun <T> max(a: T, b: T) where T: Comparable<T>"#;
        let formattedcode = r#"fun <T> max(a: T, b: T) where T : Comparable<T>"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 32, "Missing spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function declaration with an unexpected space before the colon before the return type
    #[test]
    fn given_a_function_declaration_with_an_unexpected_space_before_the_colon_before_the_return_t() {
        let code = r#"fun foo() : String = "foo""#;
        let formattedcode = r#"fun foo(): String = "foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 11, "Unexpected spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function parameter with an unexpected space before the colon
    #[test]
    fn given_a_function_parameter_with_an_unexpected_space_before_the_colon() {
        let code = r#"fun foo(bar : String) {}"#;
        let formattedcode = r#"fun foo(bar: String) {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 13, "Unexpected spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a generic function type parameter without space before the colon
    #[test]
    fn given_a_generic_function_type_parameter_without_space_before_the_colon() {
        let code = r#"fun <T: Any> trueIdentity(value: T): T = value"#;
        let formattedcode = r#"fun <T : Any> trueIdentity(value: T): T = value"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 7, "Missing spacing before \":\"")]);
        t.assert_formatted(formattedcode);
    }

    /// testFormatEOF
    #[test]
    fn testformateof() {
        let code = r#"class X
    : Y,
    Z
class A // comment
    : B
class A /*

*/
    : B
val xmlFormatter
    : String = """#;
        let formattedcode = r#"class X :
    Y,
    Z
class A : // comment
    B
class A : /*

*/
    B
val xmlFormatter: String =
    """#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 8, "Unexpected newline before \":\""),
            (4, 19, "Unexpected newline before \":\""),
            (8, 3, "Unexpected newline before \":\""),
            (10, 17, "Unexpected newline before \":\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1057 - Given some declaration with an unexpected newline before the colon > Property with colon on next line
    #[test]
    fn issue_1057_given_some_declaration_with_an_unexpected_newline_before_the_colon_property_wit() {
        let code = r#"val v1
    : Int = 1

val v2// comment
    : Int = 1

val v3 // comment
    : Int = 1

val v4
    // comment
    : Int = 1"#;
        let formattedcode = r#"val v1: Int =
    1

val v2: Int =// comment
    1

val v3: Int = // comment
    1

val v4: Int =
    // comment
    1"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 7, "Unexpected newline before \":\""),
            (4, 17, "Unexpected newline before \":\""),
            (7, 18, "Unexpected newline before \":\""),
            (11, 15, "Unexpected newline before \":\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1057 - Given some declaration with an unexpected newline before the colon > Function with colon on next line followed by body expression
    #[test]
    fn issue_1057_given_some_declaration_with_an_unexpected_newline_before_the_colon_function_wit() {
        let code = r#"fun foo1()
    : Int = 1

fun foo2()// comment
    : Int = 1

fun foo3() // comment
    : Int = 1

fun foo4()
    // comment
    : Int = 1"#;
        let formattedcode = r#"fun foo1(): Int =
    1

fun foo2(): Int =// comment
    1

fun foo3(): Int = // comment
    1

fun foo4(): Int =
    // comment
    1"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Unexpected newline before \":\""),
            (4, 21, "Unexpected newline before \":\""),
            (7, 22, "Unexpected newline before \":\""),
            (11, 15, "Unexpected newline before \":\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1057 - Given some declaration with an unexpected newline before the colon > Function with colon on next line followed by body block
    #[test]
    fn issue_1057_given_some_declaration_with_an_unexpected_newline_before_the_colon_function_wit_2() {
        let code = r#"fun foo1()
    : Int {
    1
}

fun foo2()// comment
    : Int {
    1
}

fun foo3() // comment
    : Int {
    1
}

fun foo4()
    // comment
    : Int {
    1
}"#;
        let formattedcode = r#"fun foo1(): Int {
    1
}

fun foo2(): Int {// comment
    1
}

fun foo3(): Int { // comment
    1
}

fun foo4(): Int {
    // comment
    1
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Unexpected newline before \":\""),
            (6, 21, "Unexpected newline before \":\""),
            (11, 22, "Unexpected newline before \":\""),
            (17, 15, "Unexpected newline before \":\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// detekt-cli 1.23.8 with detekt-formatting reports only the colon of `y`.
    #[test]
    fn detekt1_skips_colons_in_annotations() {
        let code = "@file: Suppress(\"x\")\n\npackage p\n\n@field: Deprecated(\"x\")\nval y:Int = 1\n";
        let issues = crate::detekt1::test_lint_issues("", true, true, code);
        let colon: Vec<(u32, u32)> = issues.iter().filter(|i| i.finding.rule == "SpacingAroundColon").map(|i| (i.line, i.column)).collect();
        assert_eq!(colon, [(6, 7)]);
    }
}

