//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundParensRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundParens.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundParens",
            rule_set: RULE_SET,
            description: "Reports spaces around parentheses",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(SpacingAroundParens { meta: meta.clone(), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct SpacingAroundParens {
    meta: RuleMeta,
    /// detekt-formatting 1.23.8 wraps ktlint 0.50.0: [`ktlint_050_spacing`].
    detekt1: bool,
}

fn kind_is(tree: &SyntaxTree, node: Option<NodeId>, kind: ktrs_syntax::SyntaxKind) -> bool {
    node.is_some_and(|n| tree.kind(n) == kind)
}

/// `isUnexpectedSpacingBeforeParenthesis()`.
fn is_unexpected_spacing_before(tree: &SyntaxTree, node: NodeId, prev_leaf: Option<NodeId>) -> bool {
    let Some(prev_leaf) = prev_leaf.filter(|p| tree.is_white_space(*p)) else { return false };
    if tree.text_contains(prev_leaf, '\n') {
        return has_no_newline_after_lpar(tree, node);
    }
    let parent = tree.parent(node);
    let grand_parent = parent.and_then(|p| tree.parent(p));
    match tree.kind(node) {
        LPAR => {
            if !parent.is_some_and(|p| matches!(tree.kind(p), VALUE_PARAMETER_LIST | VALUE_ARGUMENT_LIST)) {
                return false;
            }
            let before_ws = tree.kt_prev_leaf(prev_leaf);
            // Disallow `fun foo () {}` and `@Deprecated ("bar")`, but allow
            // `val foo: @Composable () -> Unit`.
            let between_identifier_and_element_list =
                kind_is(tree, before_ws, IDENTIFIER) && !kind_is(tree, grand_parent, FUNCTION_TYPE);
            // Disallow `constructor(string: String) : super ()`.
            let call_to_super = kind_is(tree, before_ws, SUPER_KEYWORD);
            // Disallow `class Foo constructor ()`.
            let explicit_constructor = kind_is(tree, before_ws.and_then(|l| tree.parent(l)), PRIMARY_CONSTRUCTOR);
            // Disallow `class Foo : Bar ("test")` and `class Foo : Bar<String> ("test")`.
            let super_type_call_entry = kind_is(tree, grand_parent, SUPER_TYPE_CALL_ENTRY)
                && kind_is(tree, tree.prev_sibling(prev_leaf), CONSTRUCTOR_CALLEE);
            between_identifier_and_element_list || call_to_super || explicit_constructor || super_type_call_entry
        }
        // Disallow `fn("foo" )` and `fn( )`.
        RPAR => !kind_is(tree, tree.prev_sibling(prev_leaf), LPAR),
        _ => false,
    }
}

/// `hasNoNewlineAfterLpar()`: the previous sibling is whitespace with a newline that does not
/// directly follow an LPAR, and none of the siblings between the closest preceding LPAR and that
/// whitespace contains a newline.
fn has_no_newline_after_lpar(tree: &SyntaxTree, node: NodeId) -> bool {
    let Some(parent) = tree.parent(node) else { return false };
    // Forward pass over the siblings instead of `siblings(forward = false)`.
    let mut prev: Option<NodeId> = None;
    let mut prev_prev: Option<NodeId> = None;
    // Whether a sibling after the last LPAR and before `prev` contains a newline.
    let mut newline_since_lpar = false;
    for c in tree.children(parent) {
        if c == node {
            break;
        }
        if let Some(p) = prev {
            if tree.kind(p) == LPAR {
                newline_since_lpar = false;
            } else if tree.text_contains(p, '\n') {
                newline_since_lpar = true;
            }
        }
        prev_prev = prev;
        prev = Some(c);
    }
    if !prev.is_some_and(|p| tree.is_white_space_with_newline(p)) || kind_is(tree, prev_prev, LPAR) {
        return false;
    }
    !newline_since_lpar
}

/// `hasNoOtherNewlineBeforeRpar()` for the whitespace `ws` following an LPAR.
fn has_no_other_newline_before_rpar(tree: &SyntaxTree, ws: NodeId) -> bool {
    std::iter::successors(tree.next_sibling(ws), |s| tree.next_sibling(*s))
        .take_while(|s| tree.kind(*s) != RPAR)
        .all(|s| !tree.is_white_space_with_newline(s))
}

/// `isUnexpectedSpacingAfterParenthesis()`.
fn is_unexpected_spacing_after(tree: &SyntaxTree, node: NodeId, next_leaf: Option<NodeId>) -> bool {
    if tree.kind(node) != LPAR {
        return false;
    }
    if let Some(ws) = tree.next_sibling(node).filter(|n| tree.is_white_space_with_newline(*n)) {
        if has_no_other_newline_before_rpar(tree, ws) {
            return true;
        }
    }
    let Some(next_leaf) = next_leaf else { return false };
    // `isNextLeafAComment()` (KDOC_START is the start of a DOC_COMMENT token here).
    let after = tree.kt_next_leaf(next_leaf);
    if after.is_some_and(|a| matches!(tree.kind(a), EOL_COMMENT | BLOCK_COMMENT | DOC_COMMENT)) {
        return false;
    }
    // Disallow `fn( )`, `fn( "bar")`, `( (1 + 2) / 3)` and `fn(\n)`.
    tree.is_white_space_without_newline(next_leaf)
        || (tree.is_white_space_with_newline(next_leaf) && kind_is(tree, after, RPAR))
}

/// `(spacingBefore, spacingAfter)` of ktlint 0.50.0's `SpacingAroundParensRule`: no newline
/// cases, and spacing before `(` only after an identifier (not in a function type), `super` or a
/// primary constructor's keyword, in a parameter or argument list.
fn ktlint_050_spacing(tree: &SyntaxTree, node: NodeId, prev_leaf: Option<NodeId>, next_leaf: Option<NodeId>) -> (bool, bool) {
    let prev_ws = prev_leaf.filter(|p| tree.is_white_space_without_newline(*p));
    let before_ws = prev_ws.and_then(|p| tree.kt_prev_leaf(p));
    let parent = tree.parent(node);
    let before = prev_ws.is_some()
        && if tree.kind(node) == LPAR {
            ((kind_is(tree, before_ws, IDENTIFIER) && !kind_is(tree, parent.and_then(|p| tree.parent(p)), FUNCTION_TYPE))
                || kind_is(tree, before_ws, SUPER_KEYWORD)
                || kind_is(tree, before_ws.and_then(|l| tree.parent(l)), PRIMARY_CONSTRUCTOR))
                && parent.is_some_and(|p| matches!(tree.kind(p), VALUE_PARAMETER_LIST | VALUE_ARGUMENT_LIST))
        } else {
            !kind_is(tree, before_ws, LPAR)
        };
    let after_ws = next_leaf.and_then(|n| tree.kt_next_leaf(n));
    let after = next_leaf.is_some_and(|n| tree.is_white_space(n))
        && if tree.kind(node) == LPAR {
            let n = next_leaf.expect("checked");
            (!tree.text_contains(n, '\n') || kind_is(tree, after_ws, RPAR)) && !after_ws.is_some_and(|a| matches!(tree.kind(a), EOL_COMMENT | BLOCK_COMMENT | DOC_COMMENT))
        } else {
            tree.is_white_space_without_newline(next_leaf.expect("checked")) && kind_is(tree, after_ws, RPAR)
        };
    (before, after)
}

impl Rule for SpacingAroundParens {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for (kind, text) in [(LPAR, "("), (RPAR, ")")] {
            for &node in ctx.nodes(kind) {
                let prev_leaf = tree.kt_prev_leaf(node);
                let next_leaf = tree.kt_next_leaf(node);
                let (spacing_before, spacing_after) = if self.detekt1 {
                    ktlint_050_spacing(tree, node, prev_leaf, next_leaf)
                } else {
                    (is_unexpected_spacing_before(tree, node, prev_leaf), is_unexpected_spacing_after(tree, node, next_leaf))
                };
                // Both flags imply the respective whitespace leaf exists.
                match (prev_leaf.filter(|_| spacing_before), next_leaf.filter(|_| spacing_after)) {
                    (Some(p), Some(n)) => emit_with_fix(ctx, node, tree.start(node), format!("Unexpected spacing around \"{text}\""), || {
                        vec![remove(tree, p), remove(tree, n)]
                    }),
                    (Some(p), None) => emit_with_fix(ctx, node, tree.start(p), format!("Unexpected spacing before \"{text}\""), || {
                        vec![remove(tree, p)]
                    }),
                    (None, Some(n)) => emit_with_fix(ctx, node, tree.start(node) + 1, format!("Unexpected spacing after \"{text}\""), || {
                        vec![remove(tree, n)]
                    }),
                    (None, None) => {}
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundParensRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundParens";

    /// Issue 369 - Call to super
    #[test]
    fn issue_369_call_to_super() {
        let code = r#"open class Bar
class Foo : Bar {
    constructor(string: String) : super ()
}"#;
        let formattedcode = r#"open class Bar
class Foo : Bar {
    constructor(string: String) : super()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 40, "Unexpected spacing before \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given class with superclass constructor call
    #[test]
    fn given_class_with_superclass_constructor_call() {
        let code = r#"open class Bar(param: String)
class Foo : Bar ("test")"#;
        let formattedcode = r#"open class Bar(param: String)
class Foo : Bar("test")"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 16, "Unexpected spacing before \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given class with superclass constructor call with type parameter
    #[test]
    fn given_class_with_superclass_constructor_call_with_type_parameter() {
        let code = r#"open class Bar<T>(param: T)
class Foo : Bar<String> ("test")"#;
        let formattedcode = r#"open class Bar<T>(param: T)
class Foo : Bar<String>("test")"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 24, "Unexpected spacing before \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function type inside a type projection then do not remove space before the opening parenthesis
    #[test]
    fn given_a_function_type_inside_a_type_projection_then_do_not_remove_space_before_the_opening() {
        let code = r#"val foo: Map<Foo, (Foo) -> Foo> = emptyMap()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a variable declaration with unexpected spacing around the opening parenthesis of the expression
    #[test]
    fn given_a_variable_declaration_with_unexpected_spacing_around_the_opening_parenthesis_of_the() {
        let code = r#"val foo1 = ( (1 + 2) / 3)
val foo2 = ((1 + 2) / 3)"#;
        let formattedcode = r#"val foo1 = ((1 + 2) / 3)
val foo2 = ((1 + 2) / 3)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 13, "Unexpected spacing after \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a variable declaration with unexpected spacing around the closing parenthesis of the expression
    #[test]
    fn given_a_variable_declaration_with_unexpected_spacing_around_the_closing_parenthesis_of_the() {
        let code = r#"val foo1 = ((1 + 2) / 3 )
val foo2 = ((1 + 2) / 3)"#;
        let formattedcode = r#"val foo1 = ((1 + 2) / 3)
val foo2 = ((1 + 2) / 3)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 24, "Unexpected spacing before \")\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a call to a function with an unexpected space between the function name and the opening parenthesis
    #[test]
    fn given_a_call_to_a_function_with_an_unexpected_space_between_the_function_name_and_the_open() {
        let code = r#"val foo = fn ("foo")"#;
        let formattedcode = r#"val foo = fn("foo")"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 13, "Unexpected spacing before \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a call to a function with an unexpected space before the first parameter
    #[test]
    fn given_a_call_to_a_function_with_an_unexpected_space_before_the_first_parameter() {
        let code = r#"val foo1 = fn ( "foo")
val foo2 = fn( "foo")"#;
        let formattedcode = r#"val foo1 = fn("foo")
val foo2 = fn("foo")"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 15, "Unexpected spacing around \"(\""),
            (2, 15, "Unexpected spacing after \"(\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a call to a function with an unexpected space after the last parameter
    #[test]
    fn given_a_call_to_a_function_with_an_unexpected_space_after_the_last_parameter() {
        let code = r#"val foo = fn("foo" )
val foo = fn( )"#;
        let formattedcode = r#"val foo = fn("foo")
val foo = fn()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 19, "Unexpected spacing before \")\""),
            (2, 14, "Unexpected spacing after \"(\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotation with a space before the opening parenthesis
    #[test]
    fn given_an_annotation_with_a_space_before_the_opening_parenthesis() {
        let code = r#"@Deprecated ("Foo")
val foo = "foo""#;
        let formattedcode = r#"@Deprecated("Foo")
val foo = "foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 12, "Unexpected spacing before \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function call without parameters and space between the parenthesis
    #[test]
    fn given_a_function_call_without_parameters_and_space_between_the_parenthesis() {
        let code = r#"val foo = fn( )"#;
        let formattedcode = r#"val foo = fn()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 14, "Unexpected spacing after \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function call without parameters and the closing parenthesis on a separate line
    #[test]
    fn given_a_function_call_without_parameters_and_the_closing_parenthesis_on_a_separate_line() {
        let code = r#"val foo = fn(
    )"#;
        let formattedcode = r#"val foo = fn()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 14, "Unexpected spacing after \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some correctly spaced expressions
    #[test]
    fn given_some_correctly_spaced_expressions() {
        let code = r#"val foo1 = mapOf(
    "key" to (v ?: "")
)

val foo2 = ((1 + 2) / 3)
val foo3 = (
    (1 + 2) / 3
    )
val foo4 = fn((1 + 2) / 3)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function call then allow a space after the opening parenthesis when followed by a comment
    #[test]
    fn given_a_function_call_then_allow_a_space_after_the_opening_parenthesis_when_followed_by_a() {
        let code = r#"fun main() {
    System.out.println( /** 123 */
        "test kdoc"
    )
    System.out.println( /* 123 */
        "test comment block"
    )
    System.out.println( // 123
        "test single comment"
    )
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an annotated function type then allow a space before the opening parenthesis
    #[test]
    fn given_an_annotated_function_type_then_allow_a_space_before_the_opening_parenthesis() {
        let code = r#"val myFun1: @Foo () -> Unit = {}
val myFun2: @Foo() () -> Unit = {}
val typeParameter1: (@Foo () -> Unit) -> Unit = { {} }
val typeParameter2: (@Foo() () -> Unit) -> Unit = { { } }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given class with an explicit constructor
    #[test]
    fn given_class_with_an_explicit_constructor() {
        let code = r#"class SomeClass constructor ()"#;
        let formattedcode = r#"class SomeClass constructor()"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 28, "Unexpected spacing before \"(\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2943x - Given unexpected newline before RPAR in condition
    #[test]
    fn issue_2943x_given_unexpected_newline_before_rpar_in_condition() {
        let code = r#"fun foo() {
    if (true
    ) {
        // do something
    } else {
        // do something else
    }
    while (true
    ) {
        // do something
    }
    do while (true
    ) {
        // do something
    }
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        // do something
    } else {
        // do something else
    }
    while (true) {
        // do something
    }
    do while (true) {
        // do something
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Unexpected spacing before \")\""),
            (8, 16, "Unexpected spacing before \")\""),
            (12, 19, "Unexpected spacing before \")\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2943 - Given unexpected newline after LPAR in condition
    #[test]
    fn issue_2943_given_unexpected_newline_after_lpar_in_condition() {
        let code = r#"fun foo() {
    if (
    true) {
        // do something
    } else {
        // do something else
    }
    while (
        true) {
        // do something
    }
    do while (
        true) {
        // do something
    }
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        // do something
    } else {
        // do something else
    }
    while (true) {
        // do something
    }
    do while (true) {
        // do something
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 9, "Unexpected spacing after \"(\""),
            (8, 12, "Unexpected spacing after \"(\""),
            (12, 15, "Unexpected spacing after \"(\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// detekt-cli 1.23.8 with detekt-formatting (ktlint 0.50.0) reports `Bar (`, `g (` and `h( )`,
    /// not the `(` after a newline.
    #[test]
    fn detekt1_uses_ktlint_050() {
        let code = "open class Bar(a: String)\n\nclass Foo : Bar (\"x\")\n\nfun f(a: Int, b: Int): Int {\n    val x = if\n        (a == b) {\n        1\n    } else {\n        2\n    }\n    return x\n}\n\nfun g (a: Int) = a\n\nfun h( ) = 1\n";
        let issues = crate::detekt1::test_lint_issues("", true, true, code);
        let parens: Vec<(u32, u32)> = issues.iter().filter(|i| i.finding.rule == "SpacingAroundParens").map(|i| (i.line, i.column)).collect();
        assert_eq!(parens, [(3, 16), (15, 6), (17, 7)]);
    }
}

