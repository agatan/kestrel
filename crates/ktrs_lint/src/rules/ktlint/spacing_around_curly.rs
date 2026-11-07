//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundCurlyRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundCurly.kt (detekt contributors;
//! Apache License 2.0).
//!
//! The ktlint rule reads the code style and the indent config, but only uses the latter to stop
//! when indentation is disabled (`indent_size <= 0`). The wrapper's `indentSize` never disables it
//! (non-positive values map to the default 4), so no settings are needed here.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, insert_at, remove, replace, upsert_whitespace_after, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundCurly",
            rule_set: RULE_SET,
            description: "Reports spaces around curly braces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundCurly { meta: meta.clone() }),
    }
}

struct SpacingAroundCurly {
    meta: RuleMeta,
}

fn kind_of(tree: &SyntaxTree, node: Option<NodeId>) -> Option<ktrs_syntax::SyntaxKind> {
    node.map(|n| tree.kind(n))
}

/// `shouldNotToBeSeparatedBySpace(leaf)`.
fn should_not_be_separated_by_space(tree: &SyntaxTree, leaf: Option<NodeId>) -> bool {
    matches!(
        kind_of(tree, leaf),
        Some(DOT | COMMA | RBRACKET | RPAR | SEMICOLON | SAFE_ACCESS | EXCLEXCL | LBRACKET | LPAR | COLONCOLON | RANGE | RANGE_UNTIL)
    )
}

/// Autocorrect of an unexpected newline before `{` as text edits.
///
/// ktlint moves the non-code leaves preceding the newline (when they end with a comment) after the
/// curly (`addChildren(first, last, ..)` excludes `last`, the newline itself) and replaces the newline
/// by a space. When the moved leaves start with the comment, the next format pass of ktlint adds the
/// missing space after the curly; that space is included here.
fn newline_before_lbrace_fix(tree: &SyntaxTree, node: NodeId, prev_leaf: NodeId) -> Vec<Edit> {
    let preceded_by_comment = tree.kt_prev_leaf(prev_leaf).is_some_and(|l| tree.is_part_of_comment(l));
    if !preceded_by_comment {
        return vec![replace(tree, prev_leaf, " ")];
    }
    let mut first = prev_leaf;
    for l in tree.leaves_before(prev_leaf) {
        if tree.is_code(l) {
            break;
        }
        first = l;
    }
    let moved = &tree.text()[tree.start(first) as usize..tree.start(prev_leaf) as usize];
    let mut insertion = String::with_capacity(moved.len() + 1);
    if !moved.starts_with(|c: char| c.is_whitespace()) {
        insertion.push(' ');
    }
    insertion.push_str(moved);
    vec![
        Edit { start: tree.start(first), end: tree.end(prev_leaf), replacement: " ".to_owned() },
        insert_at(tree.end(node), insertion),
    ]
}

impl Rule for SpacingAroundCurly {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for kind in [LBRACE, RBRACE] {
            for &node in ctx.nodes(kind) {
                self.visit(ctx, node);
            }
        }
    }
}

impl SpacingAroundCurly {
    fn visit(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if tree.is_part_of_string(node) {
            return;
        }
        let text = tree.node_text(node);
        let prev_leaf = tree.kt_prev_leaf(node);
        let next_leaf = tree.kt_next_leaf(node);
        let prev_is_ws = prev_leaf.is_some_and(|p| tree.is_white_space(p));
        let next_is_ws = next_leaf.is_some_and(|n| tree.is_white_space(n));
        let spacing_before;
        let spacing_after;
        if tree.kind(node) == LBRACE {
            let parent = tree.parent(node);
            let grand_parent = parent.and_then(|p| tree.parent(p));
            spacing_before = prev_is_ws
                || kind_of(tree, prev_leaf) == Some(AT)
                || (matches!(kind_of(tree, prev_leaf), Some(LPAR | LBRACKET))
                    && (kind_of(tree, parent) == Some(LAMBDA_EXPRESSION) || kind_of(tree, grand_parent) == Some(LAMBDA_EXPRESSION)));
            spacing_after = next_is_ws || kind_of(tree, next_leaf) == Some(RBRACE);
            if let Some(p) = prev_leaf {
                if tree.is_white_space_without_newline(p)
                    && matches!(kind_of(tree, tree.kt_prev_leaf(p)), Some(LPAR | AT))
                {
                    emit_with_fix(ctx, node, tree.start(node), format!("Unexpected space before \"{text}\""), || {
                        vec![remove(tree, p)]
                    });
                }
                // `hasUnexpectedNewlineBeforeLbrace()`
                if tree.is_white_space_with_newline(p) && matches!(kind_of(tree, parent), Some(CLASS_BODY | BLOCK)) {
                    emit_with_fix(ctx, node, tree.start(node), format!("Unexpected newline before \"{text}\""), || {
                        newline_before_lbrace_fix(tree, node, p)
                    });
                }
            }
        } else {
            spacing_before = prev_is_ws || kind_of(tree, prev_leaf) == Some(LBRACE);
            spacing_after = next_leaf.is_none() || next_is_ws || should_not_be_separated_by_space(tree, next_leaf);
            if let Some(n) = next_leaf.filter(|n| tree.is_white_space_without_newline(*n)) {
                if should_not_be_separated_by_space(tree, tree.kt_next_leaf(n)) {
                    emit_with_fix(ctx, node, tree.start(node), format!("Unexpected space after \"{text}\""), || {
                        vec![remove(tree, n)]
                    });
                }
            }
        }
        // ktlint fixes sequentially on the mutated tree; with independent text edits, a curly
        // directly preceded by another curly (`}}`, `{{`, `}{`) would get the space inserted twice,
        // so the space between them is left to the preceding curly's "missing spacing after" fix.
        let space_before = || {
            if matches!(kind_of(tree, prev_leaf), Some(LBRACE | RBRACE)) {
                None
            } else {
                Some(upsert_whitespace_before(tree, node, " "))
            }
        };
        match (spacing_before, spacing_after) {
            (false, false) => emit_with_fix(ctx, node, tree.start(node), format!("Missing spacing around \"{text}\""), || {
                space_before().into_iter().chain([upsert_whitespace_after(tree, node, " ")]).collect()
            }),
            (false, true) => emit_with_fix(ctx, node, tree.start(node), format!("Missing spacing before \"{text}\""), || {
                space_before().into_iter().collect()
            }),
            (true, false) => emit_with_fix(ctx, node, tree.start(node) + 1, format!("Missing spacing after \"{text}\""), || {
                vec![upsert_whitespace_after(tree, node, " ")]
            }),
            (true, true) => {}
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundCurlyRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundCurly";

    /// Given some function without spaces around the curly braces
    #[test]
    fn given_some_function_without_spaces_around_the_curly_braces() {
        let code = r#"fun foo(){println("bar")}"#;
        let formattedcode = r#"fun foo() { println("bar") }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 10, "Missing spacing around \"{\""),
            (1, 25, "Missing spacing before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some if statement without space around the curly braces
    #[test]
    fn given_some_if_statement_without_space_around_the_curly_braces() {
        let code = r#"val foo = if(true){0}else{1}"#;
        let formattedcode = r#"val foo = if(true) { 0 } else { 1 }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 19, "Missing spacing around \"{\""),
            (1, 21, "Missing spacing around \"}\""),
            (1, 26, "Missing spacing around \"{\""),
            (1, 28, "Missing spacing before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an empty block then no space is required before the closing curly brace
    #[test]
    fn given_an_empty_block_then_no_space_is_required_before_the_closing_curly_brace() {
        let code = r#"fun foo() = {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an anonymous function
    #[test]
    fn given_an_anonymous_function() {
        let code = r#"val foo1 = bar1@{ }
val foo2 = bar2@{}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function with a lambda parameter value
    #[test]
    fn given_a_function_with_a_lambda_parameter_value() {
        let code = r#"val foo1 = foo({a -> a})
val foo2 = foo({ })
val foo3 = foo({})"#;
        let formattedcode = r#"val foo1 = foo({ a -> a })
val foo2 = foo({ })
val foo3 = foo({})"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 17, "Missing spacing after \"{\""),
            (1, 23, "Missing spacing before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda > Given a lambda missing space around opening curly brace
    #[test]
    fn given_a_lambda_given_a_lambda_missing_space_around_opening_curly_brace() {
        let code = r#"val foo = find{true }?.bar"#;
        let formattedcode = r#"val foo = find { true }?.bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 15, "Missing spacing around \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda > Given a lambda missing space before opening curly brace
    #[test]
    fn given_a_lambda_given_a_lambda_missing_space_before_opening_curly_brace() {
        let code = r#"val foo = find{ true }?.bar"#;
        let formattedcode = r#"val foo = find { true }?.bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 15, "Missing spacing before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda > Given a lambda missing space after opening curly brace
    #[test]
    fn given_a_lambda_given_a_lambda_missing_space_after_opening_curly_brace() {
        let code = r#"val foo = find {true }?.bar"#;
        let formattedcode = r#"val foo = find { true }?.bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 17, "Missing spacing after \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda > Given a lambda missing space before closing curly brace
    #[test]
    fn given_a_lambda_given_a_lambda_missing_space_before_closing_curly_brace() {
        let code = r#"val foo = find { true}?.bar"#;
        let formattedcode = r#"val foo = find { true }?.bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 22, "Missing spacing before \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda > Given a lambda having unexpected space after closing curly brace
    #[test]
    fn given_a_lambda_given_a_lambda_having_unexpected_space_after_closing_curly_brace() {
        let code = r#"val foo = find { true } ?.bar"#;
        let formattedcode = r#"val foo = find { true }?.bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 23, "Unexpected space after \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 596 - Given a lambda as array index then no space is allowed between the closing curly brace and closing bracket
    #[test]
    fn issue_596_given_a_lambda_as_array_index_then_no_space_is_allowed_between_the_closing_curly() {
        let code = r#"fun <T> Array<T>.getFoo(): T = this[this.count { it == "foo" } ]"#;
        let formattedcode = r#"fun <T> Array<T>.getFoo(): T = this[this.count { it == "foo" }]"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 62, "Unexpected space after \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2675 - array access expression containing a lambda expression
    #[test]
    fn issue_2675_array_access_expression_containing_a_lambda_expression() {
        let code = r#"val foo1 = bar[{a -> a}]
val foo2 = bar[{ }]
val foo3 = bar[{}]"#;
        let formattedcode = r#"val foo1 = bar[{ a -> a }]
val foo2 = bar[{ }]
val foo3 = bar[{}]"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 17, "Missing spacing after \"{\""),
            (1, 23, "Missing spacing before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given curly braces inside a string template
    #[test]
    fn given_curly_braces_inside_a_string_template() {
        let code = r#"data class Foo(val bar: String)
val foo = Foo("foobar").also {
    println("Bar = ${it.bar}") // In real code the $ would not have been escaped
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some try-catch statements
    #[test]
    fn given_some_try_catch_statements() {
        let code = r#"fun foo(bar: String) = {}
val foo1 = try{foo("bar")}catch (e: Exception){}
val foo2 = {bar: String -> try{foo(bar)}catch (e: Exception){}}"#;
        let formattedcode = r#"fun foo(bar: String) = {}
val foo1 = try { foo("bar") } catch (e: Exception) {}
val foo2 = { bar: String -> try { foo(bar) } catch (e: Exception) {} }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 15, "Missing spacing around \"{\""),
            (2, 26, "Missing spacing around \"}\""),
            (2, 47, "Missing spacing before \"{\""),
            (3, 13, "Missing spacing after \"{\""),
            (3, 31, "Missing spacing around \"{\""),
            (3, 40, "Missing spacing around \"}\""),
            (3, 61, "Missing spacing before \"{\""),
            (3, 63, "Missing spacing after \"}\""),
            (3, 63, "Missing spacing before \"}\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some scope functions
    #[test]
    fn given_some_scope_functions() {
        let code = r#"val foo = "a".let{}.apply{}.also{}"#;
        let formattedcode = r#"val foo = "a".let {}.apply {}.also {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Missing spacing before \"{\""),
            (1, 26, "Missing spacing before \"{\""),
            (1, 33, "Missing spacing before \"{\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda resulting in a map from which the value is extract via an index lookup then no space is allowed before the index
    #[test]
    fn given_a_lambda_resulting_in_a_map_from_which_the_value_is_extract_via_an_index_lookup_then() {
        let code = r#"val foo1 = l.groupBy { it }[key]
val foo2 = l.groupBy { it } [key]"#;
        let formattedcode = r#"val foo1 = l.groupBy { it }[key]
val foo2 = l.groupBy { it }[key]"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 27, "Unexpected space after \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a lambda resulting in object of a class having an invoke function which is called then no space is allowed before call of the invoke function
    #[test]
    fn given_a_lambda_resulting_in_object_of_a_class_having_an_invoke_function_which_is_called_th() {
        let code = r#"val foo1 = l.groupBy { it }(key)
val foo2 = l.groupBy { it } (key)"#;
        let formattedcode = r#"val foo1 = l.groupBy { it }(key)
val foo2 = l.groupBy { it }(key)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 27, "Unexpected space after \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a double colon operator after instantiation of an object of the Any class then no space is allowed after the closing curly brace
    #[test]
    fn given_a_double_colon_operator_after_instantiation_of_an_object_of_the_any_class_then_no_sp() {
        let code = r#"val foo1 = object : Any() {}::class.java.classLoader
val foo2 = object : Any() {} ::class.java.classLoader"#;
        let formattedcode = r#"val foo1 = object : Any() {}::class.java.classLoader
val foo2 = object : Any() {}::class.java.classLoader"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 28, "Unexpected space after \"}\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an opening curly brace on the same line as the controlling statement > Given a class with the opening curly brace on a new line
    #[test]
    fn given_an_opening_curly_brace_on_the_same_line_as_the_controlling_statement_given_a_class_w() {
        let code = r#"class A
{
}"#;
        let formattedcode = r#"class A {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an opening curly brace on the same line as the controlling statement > Given a class with a companion object having the opening curly brace on a new line
    #[test]
    fn given_an_opening_curly_brace_on_the_same_line_as_the_controlling_statement_given_a_class_w_2() {
        let code = r#"class A {
    companion object
    {
    }
}"#;
        let formattedcode = r#"class A {
    companion object {
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 5, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an opening curly brace on the same line as the controlling statement > Given an interface with the opening curly brace on a new line
    #[test]
    fn given_an_opening_curly_brace_on_the_same_line_as_the_controlling_statement_given_an_interf() {
        let code = r#"interface A
{
}"#;
        let formattedcode = r#"interface A {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an opening curly brace on the same line as the controlling statement > Given an if-else-statement with the opening curly brace on a new line
    #[test]
    fn given_an_opening_curly_brace_on_the_same_line_as_the_controlling_statement_given_an_if_els() {
        let code = r#"val foo = if (true)
{
} else
{
}"#;
        let formattedcode = r#"val foo = if (true) {
} else {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 1, "Unexpected newline before \"{\""),
            (4, 1, "Unexpected newline before \"{\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an opening curly brace on the same line as the controlling statement > Given a do-while-statement with the opening curly brace on a new line
    #[test]
    fn given_an_opening_curly_brace_on_the_same_line_as_the_controlling_statement_given_a_do_whil() {
        let code = r#"fun main() {
    do
    {
    } while (true)
}"#;
        let formattedcode = r#"fun main() {
    do {
    } while (true)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 5, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an opening curly brace on the same line as the controlling statement > Given some function with the opening curly brace on a new line
    #[test]
    fn given_an_opening_curly_brace_on_the_same_line_as_the_controlling_statement_given_some_func() {
        let code = r#"fun foo()
{
}"#;
        let formattedcode = r#"fun foo() {
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 1, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some block with a label
    #[test]
    fn given_some_block_with_a_label() {
        let code = r#"class A { private val shouldEjectBlock = block@ { (pathProgress ?: return@block false) >= 0.85 } }"#;
        let formattedcode = r#"class A { private val shouldEjectBlock = block@{ (pathProgress ?: return@block false) >= 0.85 } }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 49, "Unexpected space before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a new line after lambda return type
    #[test]
    fn given_a_new_line_after_lambda_return_type() {
        let code = r#"fun magicNumber1(): () -> Int = { 37 }
fun magicNumber2(): () -> Int =
    { 42 }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an EOL comment before opening curly brace of function
    #[test]
    fn given_an_eol_comment_before_opening_curly_brace_of_function() {
        let code = r#"class Foo1()// a comment (originally) not preceded by a space
{
}
class Foo2() // a comment (originally) preceded by a space
{
}"#;
        let formattedcode = r#"class Foo1() { // a comment (originally) not preceded by a space
}
class Foo2() { // a comment (originally) preceded by a space
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 1, "Unexpected newline before \"{\""),
            (5, 1, "Unexpected newline before \"{\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a block comment before opening curly brace of function
    #[test]
    fn given_a_block_comment_before_opening_curly_brace_of_function() {
        let code = r#"class Foo1()/* a comment (originally) not preceded by a space */
{
}
class Foo2() /* a comment (originally) preceded by a space */
{
}"#;
        let formattedcode = r#"class Foo1() { /* a comment (originally) not preceded by a space */
}
class Foo2() { /* a comment (originally) preceded by a space */
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 1, "Unexpected newline before \"{\""),
            (5, 1, "Unexpected newline before \"{\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2355 - Given a function signature with multiple comments at an unexpected location > Multiple EOL comments at an unexpected location
    #[test]
    fn issue_2355_given_a_function_signature_with_multiple_comments_at_an_unexpected_location_mul() {
        let code = r#"fun foo(): Float
    // comment1
    // comment2
{
    return 0.0f
}"#;
        let formattedcode = r#"fun foo(): Float {
    // comment1
    // comment2
    return 0.0f
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 1, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2355 - Given a function signature with multiple comments at an unexpected location > Multiple block comments at an unexpected location
    #[test]
    fn issue_2355_given_a_function_signature_with_multiple_comments_at_an_unexpected_location_mul_2() {
        let code = r#"fun foo(): Float
    /* comment1 */
    /* comment2 */
{
    return 0.0f
}"#;
        let formattedcode = r#"fun foo(): Float {
    /* comment1 */
    /* comment2 */
    return 0.0f
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 1, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2355 - Given a function signature with multiple comments at an unexpected location > Multiple block and EOL comments at an unexpected location
    #[test]
    fn issue_2355_given_a_function_signature_with_multiple_comments_at_an_unexpected_location_mul_3() {
        let code = r#"fun foo(): Float // comment1
    /* comment2 */
{
    return 0.0f
}"#;
        let formattedcode = r#"fun foo(): Float { // comment1
    /* comment2 */
    return 0.0f
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 1, "Unexpected newline before \"{\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2359 - Given RBRACE followed by range operator then do not emit
    #[test]
    fn issue_2359_given_rbrace_followed_by_range_operator_then_do_not_emit() {
        let code = r#"val foo = emptyList<String>().count { true }..1"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2359 - Given RBRACE followed by range until operator then do not emit
    #[test]
    fn issue_2359_given_rbrace_followed_by_range_until_operator_then_do_not_emit() {
        let code = r#"val foo = emptyList<String>().count { true }..<2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a return followed by a lambda expression, then do not wrap the lambda expression
    #[test]
    fn given_a_return_followed_by_a_lambda_expression_then_do_not_wrap_the_lambda_expression() {
        let code = r#"fun foo(): () -> String {
    return {
        "Test"
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 3125 - Given an early return followed by a lambda expression, then do not join lines
    #[test]
    fn issue_3125_given_an_early_return_followed_by_a_lambda_expression_then_do_not_join_lines() {
        let code = r#"fun foo(bar: String?) {
    bar ?: return
    { print(bar) }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
