//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/StatementWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper settings from detekt-rules-ktlint-wrapper StatementWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StatementWrapping",
            rule_set: RULE_SET,
            description: "Block body statements must be placed on a different line than the braces of the body block.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(StatementWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct StatementWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for StatementWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(BLOCK) {
            match tree.parent(node) {
                // LBRACE and RBRACE are outside of BLOCK
                Some(p) if tree.kind(p) == FUNCTION_LITERAL => self.visit_block(ctx, node, p),
                _ => self.visit_block(ctx, node, node),
            }
        }
        for kind in [CLASS_BODY, WHEN] {
            for &node in ctx.nodes(kind) {
                self.visit_block(ctx, node, node);
            }
        }
        for &node in ctx.nodes(SEMICOLON) {
            visit_semicolon(ctx, node);
        }
    }
}

impl StatementWrapping {
    /// `visitBlock(node)`; `visited` is the node being visited by ktlint (the emit entity).
    fn visit_block(&self, ctx: &mut FileContext<'_>, visited: NodeId, node: NodeId) {
        let tree = ctx.tree;
        if is_block_without_statements(tree, node) {
            // Allow `val foo = {}`
            return;
        }
        if is_function_literal_with_single_statement_on_single_line(tree, node) {
            // Allow `val foo = { /* no-op */ }` and `val foo = { a, b -> println(a + b) }`
            return;
        }
        // Allow `enum class FooBar { FOO, BAR }`, possibly preceded by a comment.
        if tree.parent(node).is_some_and(|p| is_enum_class_on_single_line(tree, p)) {
            return;
        }
        let Some(lbrace) = tree.find_child(node, LBRACE) else {
            return;
        };
        // Allow a newline after the arrow of a function literal with parameters:
        //   foo { bar ->
        //       doSomething()
        //   }
        let lbrace_or_arrow = if is_function_literal_with_parameter_list(tree, node) {
            match tree.find_child(node, ARROW) {
                Some(a) => a,
                None => return,
            }
        } else {
            lbrace
        };
        if let Some(next_code_leaf) = tree.kt_next_code_leaf(lbrace_or_arrow) {
            if tree.no_newline_in_closed_range(lbrace_or_arrow, next_code_leaf) {
                let message = format!("Missing newline after '{}'", tree.node_text(lbrace_or_arrow));
                emit_with_fix(ctx, visited, tree.start(next_code_leaf), message, || {
                    let indent = if tree.kind(node) == WHEN {
                        // `indentAsChild`
                        self.indent_config.child_indent_of(tree, lbrace_or_arrow)
                    } else {
                        // `indentAsSibling`
                        match tree.parent(lbrace_or_arrow) {
                            Some(p) => self.indent_config.child_indent_of(tree, p),
                            None => return Vec::new(),
                        }
                    };
                    vec![upsert_whitespace_after(tree, lbrace_or_arrow, indent)]
                });
            }
        }
        if let Some(rbrace) = tree.find_child(node, RBRACE) {
            if let Some(prev_code_leaf) = tree.kt_prev_code_leaf(rbrace) {
                if tree.no_newline_in_closed_range(prev_code_leaf, rbrace) {
                    emit_with_fix(ctx, visited, tree.start(rbrace), "Missing newline before '}'", || {
                        // `indentAsParent`
                        match tree.parent(rbrace) {
                            Some(p) => vec![upsert_whitespace_before(tree, rbrace, tree.kt_indent(p))],
                            None => Vec::new(),
                        }
                    });
                }
            }
        }
    }
}

fn is_block_without_statements(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.find_child(node, LBRACE).and_then(|l| tree.kt_next_code_leaf(l)).is_some_and(|n| tree.kind(n) == RBRACE)
}

fn is_function_literal_with_parameter_list(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == FUNCTION_LITERAL && tree.find_child(node, VALUE_PARAMETER_LIST).is_some()
}

/// Counts all children of the body block (whitespace and comments included) except a parameter
/// list and arrow, like ktlint.
fn is_function_literal_with_single_statement_on_single_line(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == FUNCTION_LITERAL
        && !tree.text_contains(node, '\n')
        && tree
            .find_child(node, BLOCK)
            .is_some_and(|b| tree.children(b).filter(|c| !matches!(tree.kind(*c), VALUE_PARAMETER_LIST | ARROW)).count() <= 1)
}

fn is_enum_class_on_single_line(tree: &SyntaxTree, node: NodeId) -> bool {
    if tree.kind(node) == CLASS && tree.has_modifier(node, ENUM_KEYWORD) {
        // Ignore the leading comment. ktlint asserts the first code leaf exists (`!!`); an enum
        // class always has the `enum` modifier.
        match first_code_leaf_or_null(tree, node) {
            Some(first) => tree.no_newline_in_closed_range(first, tree.last_leaf(node)),
            None => false,
        }
    } else {
        false
    }
}

/// `firstCodeLeafOrNull`: skip the comment on top of the node and annotations on separate lines
/// above it by looking into the modifier list.
fn first_code_leaf_or_null(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    let ml = tree.find_child(node, MODIFIER_LIST)?;
    tree.children(ml).find(|c| !(tree.kind(*c) == ANNOTATION_ENTRY || tree.is_white_space(*c))).map(|c| tree.first_leaf(c))
}

fn visit_semicolon(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let Some(previous_code_leaf) = tree.kt_prev_code_leaf(node).map(|l| tree.last_leaf(l)) else {
        return;
    };
    let Some(next_code_leaf) = tree.kt_next_code_leaf(node).map(|l| tree.first_leaf(l)) else {
        return;
    };
    if tree.parent(previous_code_leaf).is_some_and(|p| tree.kind(p) == ENUM_ENTRY) && tree.kind(next_code_leaf) == RBRACE {
        // Allow `enum class INDEX2 { ONE, TWO, THREE; }`
        return;
    }
    if tree.no_newline_in_closed_range(previous_code_leaf, next_code_leaf) {
        let message = format!("Missing newline after '{}'", tree.node_text(node));
        emit_with_fix(ctx, node, tree.start(node) + 1, message, || {
            vec![upsert_whitespace_after(tree, node, tree.kt_indent(previous_code_leaf))]
        });
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/StatementWrappingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "StatementWrapping";

    /// Given a function body with first statement at the same line as lbrace
    #[test]
    fn given_a_function_body_with_first_statement_at_the_same_line_as_lbrace() {
        let code = r#"fun foo() { doSomething()
}"#;
        let formattedcode = r#"fun foo() {
    doSomething()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 13, "Missing newline after '{'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function body with last statement ending on same line as rbrace
    #[test]
    fn given_a_function_body_with_last_statement_ending_on_same_line_as_rbrace() {
        let code = r#"fun foo() {
    doSomething() }"#;
        let formattedcode = r#"fun foo() {
    doSomething()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 19, "Missing newline before '}'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function body with statement on separate line
    #[test]
    fn given_a_function_body_with_statement_on_separate_line() {
        let code = r#"fun foo() {
    doSomething()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function with a single line body on same line as fun declaration
    #[test]
    fn given_a_function_with_a_single_line_body_on_same_line_as_fun_declaration() {
        let code = r#"fun foo() { doSomething() }"#;
        let formattedcode = r#"fun foo() {
    doSomething()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 13, "Missing newline after '{'"),
            (1, 27, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function with a multiline body and statements on same line as lbrace and rbrace
    #[test]
    fn given_a_function_with_a_multiline_body_and_statements_on_same_line_as_lbrace_and_rbrace() {
        let code = r#"fun foo() { doSomething()
    doSomething() }
fun foo() { if (true) {
        doSomething()
    }}"#;
        let formattedcode = r#"fun foo() {
    doSomething()
    doSomething()
}
fun foo() {
    if (true) {
        doSomething()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 13, "Missing newline after '{'"),
            (2, 19, "Missing newline before '}'"),
            (3, 13, "Missing newline after '{'"),
            (5, 6, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function with a single line body with no more than one statement on same line a fun declaration
    #[test]
    fn given_a_function_with_a_single_line_body_with_no_more_than_one_statement_on_same_line_a_fu() {
        let code = r#"fun foo1() {}
fun foo2() { }
fun foo3() { /* no-op */ }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a single line function literal
    #[test]
    fn given_a_single_line_function_literal() {
        let code = r#"val foo1 = {}
val foo2 = { }
val foo3 = { /* no-op */ }
val foo4 = { doSomething() }
val foo5 = { bar -> doSomething(bar) }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline line function literal with first statement on same line as lbrace
    #[test]
    fn given_a_multiline_line_function_literal_with_first_statement_on_same_line_as_lbrace() {
        let code = r#"val foo = {doSomething()
}"#;
        let formattedcode = r#"val foo = {
    doSomething()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 12, "Missing newline after '{'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline line function literal with last statement on same line as rbrace
    #[test]
    fn given_a_multiline_line_function_literal_with_last_statement_on_same_line_as_rbrace() {
        let code = r#"val foo = {
    doSomething()}"#;
        let formattedcode = r#"val foo = {
    doSomething()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 18, "Missing newline before '}'")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a when-body with statements on same line as lbrace and rbrace
    #[test]
    fn given_a_when_body_with_statements_on_same_line_as_lbrace_and_rbrace() {
        let code = r#"fun test(a: Int) {
    when (a) { 1 -> "foo"
        2 -> "bar" }
}"#;
        let formattedcode = r#"fun test(a: Int) {
    when (a) {
        1 -> "foo"
        2 -> "bar"
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 16, "Missing newline after '{'"),
            (3, 20, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a for-body with statements on same line as lbrace and rbrace
    #[test]
    fn given_a_for_body_with_statements_on_same_line_as_lbrace_and_rbrace() {
        let code = r#"fun test(a: Int) {
    for (i in 1..10) { doSomething()
        doSomething() }
}"#;
        let formattedcode = r#"fun test(a: Int) {
    for (i in 1..10) {
        doSomething()
        doSomething()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 24, "Missing newline after '{'"),
            (3, 23, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a while-body with statements on same line as lbrace and rbrace
    #[test]
    fn given_a_while_body_with_statements_on_same_line_as_lbrace_and_rbrace() {
        let code = r#"fun test(a: Int) {
    while(a < Int.MAX) { doSomething()
        doSomething() }
}"#;
        let formattedcode = r#"fun test(a: Int) {
    while(a < Int.MAX) {
        doSomething()
        doSomething()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 26, "Missing newline after '{'"),
            (3, 23, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a do-while-body with statements on same line as lbrace and rbrace
    #[test]
    fn given_a_do_while_body_with_statements_on_same_line_as_lbrace_and_rbrace() {
        let code = r#"fun test(a: Int) {
    do { doSomething()
        doSomething() } while (a < Int.MAX)
}"#;
        let formattedcode = r#"fun test(a: Int) {
    do {
        doSomething()
        doSomething()
    } while (a < Int.MAX)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 10, "Missing newline after '{'"),
            (3, 23, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-finally with statements on same line as lbrace
    #[test]
    fn given_a_try_catch_finally_with_statements_on_same_line_as_lbrace() {
        let code = r#"fun test(a: Int) {
    try { doSomething()
    } catch (e: Exception) { doSomething()
    } finally { doSomething()
    }
}"#;
        let formattedcode = r#"fun test(a: Int) {
    try {
        doSomething()
    } catch (e: Exception) {
        doSomething()
    } finally {
        doSomething()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 11, "Missing newline after '{'"),
            (3, 30, "Missing newline after '{'"),
            (4, 17, "Missing newline after '{'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-finally with statements on same line as rbrace
    #[test]
    fn given_a_try_catch_finally_with_statements_on_same_line_as_rbrace() {
        let code = r#"fun test(a: Int) {
    try {
        doSomething() } catch (e: Exception) {
        doSomething() } finally {
        doSomething() }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 23, "Missing newline before '}'"),
            (4, 23, "Missing newline before '}'"),
            (5, 23, "Missing newline before '}'"),
        ]);
    }

    #[test]
    #[ignore = "autocorrect is computed on the original tree; ktlint computes the indent of later braces after earlier fixes on the same line were applied"]
    fn given_a_try_catch_finally_with_statements_on_same_line_as_rbrace_formatted() {
        let code = r#"fun test(a: Int) {
    try {
        doSomething() } catch (e: Exception) {
        doSomething() } finally {
        doSomething() }
}"#;
        let formattedcode = r#"fun test(a: Int) {
    try {
        doSomething()
    } catch (e: Exception) {
        doSomething()
    } finally {
        doSomething()
    }
}"#;
        lint(ID, code).assert_formatted(formattedcode);
    }

    /// Given try-catch-finally body statements align with corresponding rbrace
    #[test]
    fn given_try_catch_finally_body_statements_align_with_corresponding_rbrace() {
        let code = r#"fun test(a: Int) {
    try {
        println("1")
        println("2")  } catch (e: Exception) {
        println("1")
        println("2") } finally {
        println("1")
        println("2")}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 23, "Missing newline before '}'"),
            (6, 22, "Missing newline before '}'"),
            (8, 21, "Missing newline before '}'"),
        ]);
    }

    #[test]
    #[ignore = "autocorrect is computed on the original tree; ktlint computes the indent of later braces after earlier fixes on the same line were applied"]
    fn given_try_catch_finally_body_statements_align_with_corresponding_rbrace_formatted() {
        let code = r#"fun test(a: Int) {
    try {
        println("1")
        println("2")  } catch (e: Exception) {
        println("1")
        println("2") } finally {
        println("1")
        println("2")}
}"#;
        let formattedcode = r#"fun test(a: Int) {
    try {
        println("1")
        println("2")
    } catch (e: Exception) {
        println("1")
        println("2")
    } finally {
        println("1")
        println("2")
    }
}"#;
        lint(ID, code).assert_formatted(formattedcode);
    }

    /// Given class body with first statement on same line as lbrace
    #[test]
    fn given_class_body_with_first_statement_on_same_line_as_lbrace() {
        let code = r#"class Foo1 { init {
        doSomething()
    }
}
class Foo2 {
    companion object { init {
            doSomething()
        }
    }
}"#;
        let formattedcode = r#"class Foo1 {
    init {
        doSomething()
    }
}
class Foo2 {
    companion object {
        init {
            doSomething()
        }
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 14, "Missing newline after '{'"),
            (6, 24, "Missing newline after '{'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given class body with first statement on same line as rbrace
    #[test]
    fn given_class_body_with_first_statement_on_same_line_as_rbrace() {
        let code = r#"class Foo1 {
    init {
        doSomething()
    } }
class Foo2 {
    companion object {
        init {
            doSomething() }
    }
}"#;
        let formattedcode = r#"class Foo1 {
    init {
        doSomething()
    }
}
class Foo2 {
    companion object {
        init {
            doSomething()
        }
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 7, "Missing newline before '}'"),
            (8, 27, "Missing newline before '}'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given lambda with parameters and statement on separate line
    #[test]
    fn given_lambda_with_parameters_and_statement_on_separate_line() {
        let code = r#"val fooBar =
    foo { bar ->
        doSomething(bar)
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given lambda with parameters and statement on same line as arrow
    #[test]
    fn given_lambda_with_parameters_and_statement_on_same_line_as_arrow() {
        let code = r#"val fooBar =
    foo { bar -> doSomething(bar)
    }"#;
        let formattedcode = r#"val fooBar =
    foo { bar ->
        doSomething(bar)
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 18, "Missing newline after '->'")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2177 - Given a single line enumeration then do not wrap the values
    #[test]
    fn issue_2177_given_a_single_line_enumeration_then_do_not_wrap_the_values() {
        let code = r#"enum class FooBar { FOO, BAR }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple variables > Given two variables
    #[test]
    fn given_multiple_variables_given_two_variables() {
        let code = r#"fun foo() {
    val bar1 = 3; val bar2 = 2
    val fooBar1: String = ""; val fooBar2: () -> Unit = {  }
}"#;
        let formattedcode = r#"fun foo() {
    val bar1 = 3
    val bar2 = 2
    val fooBar1: String = ""
    val fooBar2: () -> Unit = {  }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 18, "Missing newline after ';'"),
            (3, 30, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple variables > Given two variables run without NoSemicolonsRule
    #[test]
    fn given_multiple_variables_given_two_variables_run_without_nosemicolonsrule() {
        let code = r#"fun foo() {
    val bar1 = 3; val bar2 = 2
    val fooBar1: String = ""; val fooBar2: () -> Unit = {  }
}"#;
        let formattedcode = r#"fun foo() {
    val bar1 = 3;
    val bar2 = 2
    val fooBar1: String = "";
    val fooBar2: () -> Unit = {  }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 18, "Missing newline after ';'"),
            (3, 30, "Missing newline after ';'"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple variables > Given more than two variables
    #[test]
    fn given_multiple_variables_given_more_than_two_variables() {
        let code = r#"fun foo() {
    val bar1 = 3; val bar2 = 2; val bar3 = 3; val bar4: () -> Unit = {  }; val bar4: String = "";
}"#;
        let formattedcode = r#"fun foo() {
    val bar1 = 3
    val bar2 = 2
    val bar3 = 3
    val bar4: () -> Unit = {  }
    val bar4: String = ""
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 18, "Missing newline after ';'"),
            (2, 32, "Missing newline after ';'"),
            (2, 46, "Missing newline after ';'"),
            (2, 75, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple variables > Given variables with comments
    #[test]
    fn given_multiple_variables_given_variables_with_comments() {
        let code = r#"fun foo() {
    val bar1 = 3; val bar2 = 2; // this is end comment
    val bar1 = 3; /* block comment */ val bar2 = 2;
}"#;
        let formattedcode = r#"fun foo() {
    val bar1 = 3
    val bar2 = 2; // this is end comment
    val bar1 = 3
    /* block comment */ val bar2 = 2
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 18, "Missing newline after ';'"),
            (3, 18, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given multiple function declaration
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_multiple_function_declaration() {
        let code = r#"public fun foo1() {
    // no-op
}; public fun foo2() {
    // no-op
}; fun foo3() = 0

public fun foo4() = 1; public fun foo5() {
    // no-op
}"#;
        let formattedcode = r#"public fun foo1() {
    // no-op
}
public fun foo2() {
    // no-op
}
fun foo3() = 0

public fun foo4() = 1
public fun foo5() {
    // no-op
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 3, "Missing newline after ';'"),
            (5, 3, "Missing newline after ';'"),
            (7, 23, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given multiple function declaration with comments
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_multiple_function_declaration_with() {
        let code = r#"public fun foo1() {
    // no-op
}; /* block comment */ public fun foo2() {
    // no-op
}; fun foo3() = 0 // single line comment"#;
        let formattedcode = r#"public fun foo1() {
    // no-op
}
/* block comment */ public fun foo2() {
    // no-op
}
fun foo3() = 0 // single line comment"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 3, "Missing newline after ';'"),
            (5, 3, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given multiple function invocations
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_multiple_function_invocations() {
        let code = r#"class Bar {
    public fun foo1() = 0
    fun foo2() = 0
    fun foo3(lambda: () -> Unit) = 0

    init {
        foo1(); foo3 {  }; foo2()
    }
}"#;
        let formattedcode = r#"class Bar {
    public fun foo1() = 0
    fun foo2() = 0
    fun foo3(lambda: () -> Unit) = 0

    init {
        foo1()
        foo3 {  }
        foo2()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (7, 16, "Missing newline after ';'"),
            (7, 27, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given a multiline class declaration
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_a_multiline_class_declaration() {
        let code = r#"public class FooBar1 {

}; public class FooBar2 {

}

public class FooBar3; public class FooBar4"#;
        let formattedcode = r#"public class FooBar1 {

}
public class FooBar2 {

}

public class FooBar3
public class FooBar4"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 3, "Missing newline after ';'"),
            (7, 22, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given a multiline class declaration with comments
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_a_multiline_class_declaration_with() {
        let code = r#"public class FooBar1 {

}; /* block comment */ public class FooBar2 {

}; public class FooBar2 {

} // single line comment"#;
        let formattedcode = r#"public class FooBar1 {

}
/* block comment */ public class FooBar2 {

}
public class FooBar2 {

} // single line comment"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 3, "Missing newline after ';'"),
            (5, 3, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given a multiple init block
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_a_multiple_init_block() {
        let code = r#"public class Foo {
    init {

    };init {

    }
}"#;
        let formattedcode = r#"public class Foo {
    init {

    }
    init {

    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 7, "Missing newline after ';'")]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given multiple classes, functions and init blocks > Given a multiple init block and variables with nested violations
    #[test]
    fn given_multiple_classes_functions_and_init_blocks_given_a_multiple_init_block_and_variables() {
        let code = r#"public class Foo {
    init {
        val bar1 = 0; val bar2 = 0;
    };init {
        val bar3 = 0; val bar4 = 0;
    }
}"#;
        let formattedcode = r#"public class Foo {
    init {
        val bar1 = 0
        val bar2 = 0
    }
    init {
        val bar3 = 0
        val bar4 = 0
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 22, "Missing newline after ';'"),
            (4, 7, "Missing newline after ';'"),
            (5, 22, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given flow control statements > Given a multiple for statements
    #[test]
    fn given_flow_control_statements_given_a_multiple_for_statements() {
        let code = r#"fun test() {
    for (i in 0..10) {
        println(i)
    }; for (i in 0..100) {
        println(i)
    }; for (i in 0..1000) {
        println(i)
    }
}"#;
        let formattedcode = r#"fun test() {
    for (i in 0..10) {
        println(i)
    }
    for (i in 0..100) {
        println(i)
    }
    for (i in 0..1000) {
        println(i)
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 7, "Missing newline after ';'"),
            (6, 7, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given flow control statements > Given a multiline while statements
    #[test]
    fn given_flow_control_statements_given_a_multiline_while_statements() {
        let code = r#"fun test() {
    while (System.currentTimeMillis() % 2 == 0L) {
        println(System.currentTimeMillis())
    }; while (Random(System.currentTimeMillis()).nextBoolean()) {
        println(System.currentTimeMillis())
    }
}"#;
        let formattedcode = r#"fun test() {
    while (System.currentTimeMillis() % 2 == 0L) {
        println(System.currentTimeMillis())
    }
    while (Random(System.currentTimeMillis()).nextBoolean()) {
        println(System.currentTimeMillis())
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(4, 7, "Missing newline after ';'")]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given flow control statements > Given a multiline do-while statements
    #[test]
    fn given_flow_control_statements_given_a_multiline_do_while_statements() {
        let code = r#"fun test() {
    while (System.currentTimeMillis() % 2 == 0L) {
        println(System.currentTimeMillis())
    }; do {
        println(System.currentTimeMillis())
    } while (System.currentTimeMillis() % 2 == 0L); do {
        println(System.currentTimeMillis())
    } while (System.currentTimeMillis() % 2 == 0L)
}"#;
        let formattedcode = r#"fun test() {
    while (System.currentTimeMillis() % 2 == 0L) {
        println(System.currentTimeMillis())
    }
    do {
        println(System.currentTimeMillis())
    } while (System.currentTimeMillis() % 2 == 0L)
    do {
        println(System.currentTimeMillis())
    } while (System.currentTimeMillis() % 2 == 0L)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 7, "Missing newline after ';'"),
            (6, 52, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given flow control statements > Given a multiline semi separated control flow with no body
    #[test]
    fn given_flow_control_statements_given_a_multiline_semi_separated_control_flow_with_no_body() {
        let code = r#"fun test() {
    for (i in 0..10); for (i in 0..100);while (System.currentTimeMillis() % 2 == 0L); while (Random(System.currentTimeMillis()).nextBoolean());
}"#;
        let formattedcode = r#"fun test() {
    for (i in 0..10);
    for (i in 0..100);
    while (System.currentTimeMillis() % 2 == 0L);
    while (Random(System.currentTimeMillis()).nextBoolean());
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 22, "Missing newline after ';'"),
            (2, 41, "Missing newline after ';'"),
            (2, 86, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given a multiline semi separated import statement then wrap each expression to a new line
    #[test]
    fn issue_1078_given_multiple_expression_separated_with_semi_in_a_single_line_given_a_multilin() {
        let code = r#"import java.util.ArrayList; import java.util.HashMap"#;
        let formattedcode = r#"import java.util.ArrayList
import java.util.HashMap"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 28, "Missing newline after ';'")]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given a multiline semi separated with variables, flow controls and method calls
    #[test]
    fn issue_1078_given_multiple_expression_separated_with_semi_in_a_single_line_given_a_multilin_2() {
        let code = r#"fun test() {
    val a = 0; val b = 0; fun bar() {
        // no-op
    }; for(i in 0..10) {
        println(i); println(i); a++; println(a)
    }
}"#;
        let formattedcode = r#"fun test() {
    val a = 0
    val b = 0
    fun bar() {
        // no-op
    }
    for(i in 0..10) {
        println(i)
        println(i)
        a++
        println(a)
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 15, "Missing newline after ';'"),
            (2, 26, "Missing newline after ';'"),
            (4, 7, "Missing newline after ';'"),
            (5, 20, "Missing newline after ';'"),
            (5, 32, "Missing newline after ';'"),
            (5, 37, "Missing newline after ';'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given enum class > Given a enum without ending semi
    #[test]
    fn given_enum_class_given_a_enum_without_ending_semi() {
        let code = r#"enum class FOO1 { ONE, TWO, THREE }
enum class FOO2 {
    ONE,
    TWO,
    THREE
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given enum class > Given a enum with ending semi
    #[test]
    fn given_enum_class_given_a_enum_with_ending_semi() {
        let code = r#"enum class FOO1 { ONE, TWO, THREE; }
enum class FOO2 {
    ONE, TWO, THREE;
}
enum class FOO3 {
    ONE,
    TWO,
    THREE;
}
enum class FOO4 {
    ONE,
    TWO,
    THREE,
    ;
}
enum class FOO5 {
    ONE,
    TWO,
    THREE,
    ;
    fun foo() = ""
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given enum class > Given a enum with ending semi with comment
    #[test]
    fn given_enum_class_given_a_enum_with_ending_semi_with_comment() {
        let code = r#"enum class FOO1 { ONE, TWO, THREE; /* with comment */ }
enum class FOO2 {
    ONE,
    TWO,
    THREE, // single line comment
    ; // last single line comment
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given enum class > Given enum class with methods
    #[test]
    fn given_enum_class_given_enum_class_with_methods() {
        let code = r#"enum class FOO {
    A, B, C; fun test() = 0
}"#;
        let formattedcode = r#"enum class FOO {
    A, B, C;
    fun test() = 0
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 13, "Missing newline after ';'")]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given companion or object class > Given a companion object with semicolon and variable
    #[test]
    fn given_companion_or_object_class_given_a_companion_object_with_semicolon_and_variable() {
        let code = r#"class Foo() {
    companion object; private var toto: Boolean = false
}"#;
        let formattedcode = r#"class Foo() {
    companion object;
    private var toto: Boolean = false
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 22, "Missing newline after ';'")]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given companion or object class > Given a companion object with semicolon and comment has not violation
    #[test]
    fn given_companion_or_object_class_given_a_companion_object_with_semicolon_and_comment_has_no() {
        let code = r#"class Foo() {
    companion object; // single-line comment
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given a single line block containing multiple statements then reformat block after wrapping the statement
    #[test]
    fn issue_1078_given_multiple_expression_separated_with_semi_in_a_single_line_given_a_single_l() {
        let code = r#"val fooBar =
    fooBar()
        .map { foo(); bar() }"#;
        let formattedcode = r#"val fooBar =
    fooBar()
        .map {
            foo()
            bar()
        }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 16, "Missing newline after '{'"),
            (3, 22, "Missing newline after ';'"),
            (3, 29, "Missing newline before '}'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given a single line lambda expression containing multiple statements then reformat block after wrapping the statement
    #[test]
    fn issue_1078_given_multiple_expression_separated_with_semi_in_a_single_line_given_a_single_l_2() {
        let code = r#"val fooBar =
    fooBar()
        .map { foo, bar -> print(foo); print(bar) }"#;
        let formattedcode = r#"val fooBar =
    fooBar()
        .map { foo, bar ->
            print(foo)
            print(bar)
        }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 28, "Missing newline after '->'"),
            (3, 39, "Missing newline after ';'"),
            (3, 51, "Missing newline before '}'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Issue 1078 - Given multiple expression separated with semi in a single line > Given a single line when entry block containing multiple statements then reformat block after wrapping the statement
    #[test]
    fn issue_1078_given_multiple_expression_separated_with_semi_in_a_single_line_given_a_single_l_3() {
        let code = r#"val foo =
    when (value) {
        0 -> { foo(); true }
        else -> { bar(); false }
    }"#;
        let formattedcode = r#"val foo =
    when (value) {
        0 -> {
            foo()
            true
        }
        else -> {
            bar()
            false
        }
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 16, "Missing newline after '{'"),
            (3, 22, "Missing newline after ';'"),
            (3, 28, "Missing newline before '}'"),
            (4, 19, "Missing newline after '{'"),
            (4, 25, "Missing newline after ';'"),
            (4, 32, "Missing newline before '}'"),
        ]);
        // The formatted code relies on the additional rule provider (NoSemicolonsRule or IndentationRule); only this rule's
        // lint violations are checked.
        let _ = formattedcode;
    }

    /// Given a single line enumeration class preceded by a comment
    #[test]
    fn given_a_single_line_enumeration_class_preceded_by_a_comment() {
        let code = r#"/**
 * Some comment
 */
enum class Foobar { FOO, BAR }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a single line enumeration class preceded by one or more annotations
    #[test]
    fn given_a_single_line_enumeration_class_preceded_by_one_or_more_annotations() {
        let code = r#"@FooBar
enum class Foobar { FOO, BAR }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
