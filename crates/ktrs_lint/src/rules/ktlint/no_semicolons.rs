//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoSemicolonsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoSemicolons.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoSemicolons",
            rule_set: RULE_SET,
            description: "Detects semicolons",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoSemicolons { meta: meta.clone() }),
    }
}

struct NoSemicolons {
    meta: RuleMeta,
}

impl Rule for NoSemicolons {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(SEMICOLON) {
            let next_leaf = tree.kt_next_leaf(node);
            if does_not_require_pre_semi(tree, next_leaf) && is_no_semicolon_required_after(tree, node) {
                emit_with_fix(ctx, node, tree.start(node), "Unnecessary semicolon", || {
                    let prev_leaf = tree.kt_prev_leaf(node);
                    let mut start = tree.start(node);
                    if let Some(prev) = prev_leaf.filter(|p| tree.is_white_space(*p)) {
                        if next_leaf.is_none_or(|n| tree.is_white_space(n)) {
                            start = tree.start(prev);
                        }
                    }
                    vec![Edit { start, end: tree.end(node), replacement: String::new() }]
                });
            } else if !next_leaf.is_some_and(|n| tree.is_white_space(n)) {
                if tree.kt_prev_leaf(node).is_some_and(|p| tree.is_white_space_with_newline(p)) {
                    continue;
                }
                emit_with_fix(ctx, node, tree.start(node) + 1, "Missing spacing after \";\"", || {
                    vec![upsert_whitespace_after(tree, node, " ")]
                });
            }
        }
    }
}

fn does_not_require_pre_semi(tree: &SyntaxTree, leaf: Option<NodeId>) -> bool {
    let Some(leaf) = leaf else { return true };
    if !tree.is_white_space(leaf) {
        return false;
    }
    // KDoc is a single (non-code) token here, so `findParentByType(KDOC)` never applies.
    let next = tree.kt_next_leaf_matching(leaf, |it| tree.is_code(it) && tree.ancestor_of_kind(it, ANNOTATION_ENTRY).is_none());
    match next {
        None => true,
        Some(n) => tree.text_contains(leaf, '\n') && tree.kind(n) != LBRACE,
    }
}

fn is_no_semicolon_required_after(tree: &SyntaxTree, node: NodeId) -> bool {
    if let Some(prev_code_leaf) = tree.kt_prev_code_leaf(node) {
        if tree.kind(prev_code_leaf) == OBJECT_KEYWORD {
            // https://github.com/pinterest/ktlint/issues/281
            return false;
        }
        if let Some(parent) = tree.parent(prev_code_leaf) {
            if is_loop_without_body(tree, parent) {
                // https://github.com/pinterest/ktlint/issues/955
                return false;
            }
            if is_if_expression_without_then(tree, parent) {
                return false;
            }
        }
    }
    // In case of an enum entry the semicolon (e.g. the node) is a direct child node of enum entry
    if tree.parent(node).is_some_and(|p| tree.kind(p) == ENUM_ENTRY) {
        return is_last_code_leaf_before_closing_of_class_body(tree, node);
    }
    !is_enum_class_without_values(tree, node)
}

fn is_loop_without_body(tree: &SyntaxTree, node: NodeId) -> bool {
    matches!(tree.kind(node), WHILE | FOR) && tree.find_child(node, BODY).is_some_and(|b| tree.first_child(b).is_none())
}

fn is_if_expression_without_then(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == IF && tree.find_child(node, THEN).is_some_and(|t| tree.first_child(t).is_none())
}

fn is_last_code_leaf_before_closing_of_class_body(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.ancestor_of_kind(node, CLASS_BODY)
        .and_then(|body| tree.kt_prev_code_leaf(tree.last_child_leaf_or_self(body)))
        == Some(node)
}

fn is_enum_class_without_values(tree: &SyntaxTree, node: NodeId) -> bool {
    if is_last_code_leaf_before_closing_of_class_body(tree, node) {
        return false;
    }
    let Some(body) = tree.ancestor_of_kind(node, CLASS_BODY) else { return false };
    let first = tree.first_child(body);
    if first.and_then(|f| tree.next_code_sibling(f)) != Some(node) {
        return false;
    }
    tree.ancestor_of_kind(body, CLASS).is_some_and(|c| tree.has_modifier(c, ENUM_KEYWORD))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoSemicolonsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoSemicolons";

    /// Given a package statement followed by a comma then return a lint error
    #[test]
    fn given_a_package_statement_followed_by_a_comma_then_return_a_lint_error() {
        let code = r#"package a.b.c;"#;
        let formattedcode = r#"package a.b.c"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 14, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Given multiple statements on a single line then do no return a lint error
    #[test]
    fn given_multiple_statements_on_a_single_line_then_do_no_return_a_lint_error() {
        let code = r#"val foo = "foo"; val bar = "bar"
fun name() { a(); return b }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a semi colon at the start of a line and not followed by code or comment on the same line then do report a lint error
    #[test]
    fn given_a_semi_colon_at_the_start_of_a_line_and_not_followed_by_code_or_comment_on_the_same() {
        let code = r#"fun foo() {
    ;
    bar()
    ;

    bar()

    ;
}"#;
        let formattedcode = r#"fun foo() {
    bar()

    bar()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 5, "Unnecessary semicolon"),
            (4, 5, "Unnecessary semicolon"),
            (8, 5, "Unnecessary semicolon"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a semi colon at the start of a line and followed by code or comment on the same line then do report a lint error
    #[test]
    #[ignore = "Disabled upstream: To be implemented"]
    fn given_a_semi_colon_at_the_start_of_a_line_and_followed_by_code_or_comment_on_the_same_line() {
        let code = r#";val fooBar = "fooBar"
;// some comment"#;
        let formattedcode = r#"val fooBar = "fooBar"
// some comment"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 1, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a semi colon at the start of a block then do report a lint error
    #[test]
    #[ignore = "Disabled upstream: To be implemented"]
    fn given_a_semi_colon_at_the_start_of_a_block_then_do_report_a_lint_error() {
        let code = r#"fun name() { ; a() }"#;
        let formattedcode = r#"fun name() { a() }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 13, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a semi colon at end of a block then do report a lint error
    #[test]
    #[ignore = "Disabled upstream: To be implemented"]
    fn given_a_semi_colon_at_end_of_a_block_then_do_report_a_lint_error() {
        let code = r#"fun name() { a(); }"#;
        let formattedcode = r#"fun name() { a() }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 16, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a call to function with an optional lambda as last parameter which is omitted, followed by function call on a lambda receiver requires a semicolon in between
    #[test]
    fn given_a_call_to_function_with_an_optional_lambda_as_last_parameter_which_is_omitted_follow() {
        let code = r#"fun fooBar1() {
    // Removing this semicolon on next line results in compile errors!
    foo("some-foo");
    {
        // Do something
    }.bar()
}

fun fooBar2() {
    // Removing this semicolon on next line results in compile errors!
    foo("some-foo"); { /* Do something */ }.bar()
}

// This code is here just to demonstrate why the semicolon after the call to foo is important when the
// optional lambda is omitted
fun foo(input: String, block: ((String) -> Unit)? = null) {
    if (block != null) {
        block(input)
    } else {
        input
    }
}

// This code is here just to demonstrate why the semicolon after the call to foo is important when the
// optional lambda is omitted
fun <R> (() -> R).bar() {
    // Do something
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given multiple statements on a single line and semicolon not followed by space then do return a lint error
    #[test]
    fn given_multiple_statements_on_a_single_line_and_semicolon_not_followed_by_space_then_do_ret() {
        let code = r#"fun name() { a();return b }"#;
        let formattedcode = r#"fun name() { a(); return b }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 18, "Missing spacing after \";\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function declaration followed by a comma then return a lint error
    #[test]
    fn given_a_function_declaration_followed_by_a_comma_then_return_a_lint_error() {
        let code = r#"fun main() {};"#;
        let formattedcode = r#"fun main() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 14, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 281 - Given a companion object without block and followed by semicolon then do not return a lint error
    #[test]
    fn issue_281_given_a_companion_object_without_block_and_followed_by_semicolon_then_do_not_ret() {
        let code = r#"class A1 {
    companion object;
}
class A2 {
    companion object ;
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 281 - Given a companion object followed by a block and semicolon then do return a lint error
    #[test]
    fn issue_281_given_a_companion_object_followed_by_a_block_and_semicolon_then_do_return_a_lint() {
        let code = r#"class A {
    companion object {
        const val emptyString = ""
    };
}"#;
        let formattedcode = r#"class A {
    companion object {
        const val emptyString = ""
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 6, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a KDoc with an identifier followed by a semicolon then do not return a lint error
    #[test]
    fn given_a_kdoc_with_an_identifier_followed_by_a_semicolon_then_do_not_return_a_lint_error() {
        let code = r#"/**
 * [x];
 */
fun foo() {
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a lambda call followed by an annotated block then do not return a lint error
    #[test]
    fn given_a_lambda_call_followed_by_an_annotated_block_then_do_not_return_a_lint_error() {
        let code = r#"annotation class Ann
val f: () -> String = run {
    listOf(1).map {
        it + it
    };
    // Removing the semicolon on the line above results in a compile error!
    @Ann
    { "" }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a lambda call followed by a block then do not return a lint error
    #[test]
    fn given_a_lambda_call_followed_by_a_block_then_do_not_return_a_lint_error() {
        let code = r#"val f: () -> String = run {
    listOf(1).map {
        it + it
    };
    // Removing the semicolon on the line above results in a compile error!
    { "" }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a lambda call followed by a block preceded with a KDoc then do not return a lint error
    #[test]
    fn given_a_lambda_call_followed_by_a_block_preceded_with_a_kdoc_then_do_not_return_a_lint_err() {
        let code = r#"val f: () -> String = run {
    listOf(1).map {
        it + it
    };
    /**
     * kdoc
     */
    { "" }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an enumeration > Given an enumeration and the list of values is followed by a declaration then do not return a lint error
    #[test]
    fn given_an_enumeration_given_an_enumeration_and_the_list_of_values_is_followed_by_a_declarat() {
        let code = r#"enum class E1 {
    ONE, TWO;
    fun fn() {}
}
enum class E2 {
    ONE, TWO;
    val foo = "foo"
}
enum class E3 {
    ONE, TWO;
    private companion object {
       val foo = "foo"
   }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an enumeration > Issue 1733 - Given an enumeration with primary constructor and the list of values is followed by a code element then do not return a lint error
    #[test]
    fn given_an_enumeration_issue_1733_given_an_enumeration_with_primary_constructor_and_the_list() {
        let code = r#"enum class E1(bar: String) {
    ONE("one"),
    TWO("two");
    fun fn() {}
}
enum class E2(bar: String) {
    ONE("one"),
    TWO("two");
    val foo = "foo"
}
enum class E3(bar: String) {
    ONE("one"),
    TWO("two");
    private companion object {
       val foo = "foo"
   }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an enumeration > Given an enumeration and the list of values is closed with an EOL comment followed by a semicolon on the next line then do not return a lint error
    #[test]
    fn given_an_enumeration_given_an_enumeration_and_the_list_of_values_is_closed_with_an_eol_com() {
        let code = r#"enum class Test {
    ONE
    // comment
    ;
}
enum class Foo(bar: String) {
    ONE("one")
    // comment
    ;
}"#;
        let formattedcode = r#"enum class Test {
    ONE
    // comment
}
enum class Foo(bar: String) {
    ONE("one")
    // comment
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 5, "Unnecessary semicolon"),
            (9, 5, "Unnecessary semicolon"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an enumeration > Given an enumeration and the list of values is closed with a semicolon not followed by statements then do return a lint error
    #[test]
    fn given_an_enumeration_given_an_enumeration_and_the_list_of_values_is_closed_with_a_semicolo() {
        let code = r#"enum class E1 {
    A,
    B;
}
enum class E2 {
    A,
    B // comment
    ;
}
enum class E3 {
    ;
}
enum class E4 {
    // comment
    ;
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 6, "Unnecessary semicolon"),
            (8, 5, "Unnecessary semicolon"),
            (11, 5, "Unnecessary semicolon"),
            (15, 5, "Unnecessary semicolon"),
        ]);
    }

    /// Given an enumeration > Given an enumeration with a primary constructor and the list of values is closed with a semicolon not followed by statements then do return a lint error
    #[test]
    fn given_an_enumeration_given_an_enumeration_with_a_primary_constructor_and_the_list_of_value() {
        let code = r#"enum class Foo1(bar: String) {
    A(1),
    B(2);
}
enum class Foo2(bar: String) {
    A(1),
    B(2) // comment
    ;
}
enum class Foo3(bar: String) {
    ;
}
enum class Foo4(bar: String) {
    // comment
    ;
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Unnecessary semicolon"),
            (8, 5, "Unnecessary semicolon"),
            (11, 5, "Unnecessary semicolon"),
            (15, 5, "Unnecessary semicolon"),
        ]);
    }

    /// Given a for loop with an empty body then do not report a lint error
    #[test]
    fn given_a_for_loop_with_an_empty_body_then_do_not_report_a_lint_error() {
        let code = r#"fun test(list: List<Int>) {
    for (i in list);
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a while loop with an empty body then do not report a lint error
    #[test]
    fn given_a_while_loop_with_an_empty_body_then_do_not_report_a_lint_error() {
        let code = r#"fun test() {
    while (true);
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a do-while loop with an empty body then do report a lint error
    #[test]
    fn given_a_do_while_loop_with_an_empty_body_then_do_report_a_lint_error() {
        let code = r#"fun test() {
    do while (true);
}"#;
        let formattedcode = r#"fun test() {
    do while (true)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 20, "Unnecessary semicolon")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an if-statement with an empty body then do not report a lint error
    #[test]
    fn given_an_if_statement_with_an_empty_body_then_do_not_report_a_lint_error() {
        let code = r#"fun testIf() {
    if (true);
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2771 - Given an enum class without enum entry, and containing some code after the semi then do not report a lint error
    #[test]
    fn issue_2771_given_an_enum_class_without_enum_entry_and_containing_some_code_after_the_semi() {
        let code = r#"enum class Foo {
    ;

    fun foo() {
        // do something
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2771 - Given an enum class without enum entry, and some comment before and some code after the semi then do not report a lint error
    #[test]
    fn issue_2771_given_an_enum_class_without_enum_entry_and_some_comment_before_and_some_code_af() {
        let code = r#"enum class Foo {
    // NO-OP
    ;

    fun foo() {
        // do something
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

}
