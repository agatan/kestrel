//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ArgumentListWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ArgumentListWrapping.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, insert_at, max_line_length, remove, replace, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ArgumentListWrapping",
            rule_set: RULE_SET,
            description: "Reports incorrect argument list wrapping",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(ArgumentListWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config), max_line_length: max_line_length(config), ignore_threshold: config.int_or("ignoreRuleParameterThreshold", 8) }),
    }
}

struct ArgumentListWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
    max_line_length: usize,
    /// `IGNORE_WHEN_PARAMETER_COUNT_GREATER_OR_EQUAL_THAN_PROPERTY` (`ignoreRuleParameterThreshold`).
    ignore_threshold: i64,
}

impl Rule for ArgumentListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(VALUE_ARGUMENT_LIST) {
            if !self.need_to_wrap_argument_list(tree, node) {
                continue;
            }
            for child in tree.children(node) {
                self.wrap_argument_in_list(ctx, child);
            }
        }
    }
}

impl ArgumentListWrapping {
    fn need_to_wrap_argument_list(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let first_next = tree.first_child(node).and_then(|f| tree.next_sibling(f));
        if first_next.is_some_and(|n| tree.kind(n) == RPAR)
            || tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL)
            || tree.children(node).filter(|c| tree.kind(*c) == VALUE_ARGUMENT).count() as i64 > self.ignore_threshold
        {
            return false;
        }
        text_contains_ignoring_lambda(tree, node) || self.exceeds_max_line_length(tree, node)
    }

    fn exceeds_max_line_length(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        if self.max_line_length == super::common::MAX_LINE_LENGTH_OFF || tree.text_contains(node, '\n') {
            return false;
        }
        let leaves = tree.leaves_on_line(node);
        tree.line_length(tree.drop_trailing_eol_comment(&leaves)) > self.max_line_length
    }

    fn intended_indent(&self, tree: &SyntaxTree, child: NodeId) -> String {
        let Some(parent) = tree.parent(child) else { return "\n".to_owned() };
        let mut fix: i64 = if has_type_argument_list_in_front(tree, parent) || is_part_of_dot_qualified_assignment_expression(tree, parent) { -1 } else { 0 };
        if is_on_same_line_as_control_flow_keyword(tree, parent) {
            fix += 1;
        }
        if tree.kind(child) == VALUE_ARGUMENT {
            fix += 1;
        }
        let level = self.indent_config.indent_level_from(tree.kt_indent_without_newline(parent)) as i64 + fix;
        format!("\n{}", self.indent_config.indent().repeat(level.max(0) as usize))
    }

    fn wrap_argument_in_list(&self, ctx: &mut FileContext<'_>, child: NodeId) {
        let tree = ctx.tree;
        let Some(list) = tree.parent(child) else { return };
        match tree.kind(child) {
            LPAR => {
                if let Some(prev) = tree.kt_prev_leaf(child).filter(|p| tree.is_white_space_with_newline(*p)) {
                    emit_with_fix(ctx, list, tree.start(child), "Unnecessary newline before \"(\"", || vec![remove(tree, prev)]);
                }
            }
            VALUE_ARGUMENT | RPAR => {
                let message = if tree.kind(child) == VALUE_ARGUMENT {
                    "Argument should be on a separate line (unless all arguments can fit a single line)"
                } else {
                    "Missing newline before \")\""
                };
                let prev = prev_white_space_with_newline(tree, child).or_else(|| tree.kt_prev_leaf(child));
                match prev {
                    Some(p) if tree.is_white_space_with_newline(p) => {}
                    Some(p) if tree.is_white_space(p) => {
                        emit_with_fix(ctx, list, tree.start(child), message, || vec![replace(tree, p, self.intended_indent(tree, child))]);
                    }
                    _ => {
                        emit_with_fix(ctx, list, tree.start(child), message, || vec![insert_at(tree.start(child), self.intended_indent(tree, child))]);
                    }
                }
            }
            _ => {}
        }
    }
}

/// `textContainsIgnoringLambda('\n')`.
fn text_contains_ignoring_lambda(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).any(|c| {
        (tree.is_white_space(c) && tree.text_contains(c, '\n'))
            || (tree.kind(c) == COLLECTION_LITERAL_EXPRESSION && tree.text_contains(c, '\n'))
            || (tree.kind(c) == VALUE_ARGUMENT && tree.children(c).any(|cc| text_contains_ignoring_lambda(tree, cc)))
    })
}

fn has_type_argument_list_in_front(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node)
        .and_then(|p| tree.find_child(p, TYPE_ARGUMENT_LIST))
        .is_some_and(|l| tree.children(l).any(|c| tree.is_white_space_with_newline(c)))
}

fn is_part_of_dot_qualified_assignment_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node)
        .and_then(|p| tree.parent(p))
        .filter(|b| tree.kind(*b) == BINARY_EXPRESSION)
        .is_some_and(|b| {
            tree.first_child(b).is_some_and(|f| tree.kind(f) == DOT_QUALIFIED_EXPRESSION)
                && tree.find_child(b, OPERATION_REFERENCE).and_then(|o| tree.first_child(o)).is_some_and(|f| tree.kind(f) == EQ)
        })
}

fn prev_white_space_with_newline(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    let mut prev = tree.kt_prev_leaf(node);
    while let Some(p) = prev {
        if !(tree.is_white_space(p) || tree.is_part_of_comment(p)) {
            break;
        }
        if tree.is_white_space_with_newline(p) {
            return Some(p);
        }
        prev = tree.kt_prev_leaf(p);
    }
    None
}

/// `isOnSameLineAsControlFlowKeyword()` (TokenSets.CONTROL_FLOW_KEYWORDS).
fn is_on_same_line_as_control_flow_keyword(tree: &SyntaxTree, node: NodeId) -> bool {
    let mut prev = tree.kt_prev_leaf(node);
    while let Some(p) = prev {
        if matches!(tree.kind(p), IF_KEYWORD | WHEN_KEYWORD | TRY_KEYWORD | OBJECT_KEYWORD | FOR_KEYWORD | WHILE_KEYWORD | DO_KEYWORD) {
            return true;
        }
        if tree.is_white_space_with_newline(p) {
            return false;
        }
        prev = tree.kt_prev_leaf(p);
    }
    false
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ArgumentListWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::LintTest;

/// The ktlint test class adds `MaxLineLengthRule`; ktlint_official disables the parameter threshold.
fn lint(id: &'static str, code: &str) -> LintTest {
    crate::rules::ktlint::test_support::lint(id, code)
        .with_max_line_length_rule()
        .official_default("ignoreRuleParameterThreshold", i32::MAX)
}

const ID: &str = "ArgumentListWrapping";

/// Given a function call and not all arguments are on the same line
#[test]
fn given_a_function_call_and_not_all_arguments_are_on_the_same_line() {
    let code = r#"val x = f(
    a,
    b, c
)"#;
    let formattedcode = r#"val x = f(
    a,
    b,
    c
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(3, 8, "Argument should be on a separate line (unless all arguments can fit a single line)")]);
    t.assert_formatted(formattedcode);
}

/// Given a nested function call and not all parameters in the nested call are on the same line
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn given_a_nested_function_call_and_not_all_parameters_in_the_nested_call_are_on_the_same_lin() {
    let code = r#"val x = test(
    one("a", "b",
    "c"),
    "Two"
)"#;
    let formattedcode = r#"val x = test(
    one(
        "a",
        "b",
        "c"
    ),
    "Two"
)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 9, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (2, 14, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (3, 8, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that not all parameters in a function call fit on a single line
#[test]
fn given_that_not_all_parameters_in_a_function_call_fit_on_a_single_line() {
    let code = r#"// Max line length marker:      #
val foobar = foobar(foo, bar, baz)"#;
    let formattedcode = r#"// Max line length marker:      #
val foobar = foobar(
    foo,
    bar,
    baz
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 21, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (2, 26, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (2, 31, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (2, 34, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given lambda arguments containing a line break are ignored
#[test]
fn given_lambda_arguments_containing_a_line_break_are_ignored() {
    let code = r#"abstract class A(init: String.() -> Int)
class B : A({
    toInt()
})

fun test(a: Any, b: (Any) -> Any) {
    test(a = "1", b = {
        it.toString()
    })
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 928 - Given a lambda argument containing a line break
#[test]
fn issue_928_given_a_lambda_argument_containing_a_line_break() {
    let code = r#"val foo =
    foo(
        bar.apply {
        // stuff
        }
    )"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1010 - Given a lambda containing a line break and a line in that lambda exceeds the max line limit 
#[test]
fn issue_1010_given_a_lambda_containing_a_line_break_and_a_line_in_that_lambda_exceeds_the_ma() {
    let code = r#"abstract class A(init: String.() -> Int)
class B : A({
    toInt() // This line exceeds the line limit but will not be reported
})

val foo1 =
    test(a = "1", b = {
        it.toString() // This line exceeds the line limit but will not be reported
    })
val foo2 =
    test(a = "1")
val foo3 =
    test(a = "1", b = "2")"#;
    let formattedcode = r#"abstract class A(init: String.() -> Int)
class B : A({
    toInt() // This line exceeds the line limit but will not be reported
})

val foo1 =
    test(a = "1", b = {
        it.toString() // This line exceeds the line limit but will not be reported
    })
val foo2 =
    test(a = "1")
val foo3 =
    test(
        a = "1",
        b = "2"
    )"#;
    let t = lint(ID, code).max_line_length(20);
    t.assert_violations(&[
        (13, 10, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (13, 19, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (13, 26, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda in an argument of a function call which also contains a line break outside of the lambda
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn given_a_lambda_in_an_argument_of_a_function_call_which_also_contains_a_line_break_outside() {
    let code = r#"val foo1 =
    foo(
        a = "1", b = {
        it.toString()
    })
val foo2 =
    foo("1",
        { it.toString() })"#;
    let formattedcode = r#"val foo1 =
    foo(
        a = "1",
        b = {
            it.toString()
        }
    )
val foo2 =
    foo(
        "1",
        { it.toString() }
    )"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 18, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (5, 6, "Missing newline before \")\""),
        (7, 9, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (8, 26, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a lambda in an argument of a function call which does not contains a line break outside of the lambda
#[test]
fn given_a_lambda_in_an_argument_of_a_function_call_which_does_not_contains_a_line_break_outs() {
    let code = r#"val foo =
    foo(a = "1", b = {
        it.toString()
    }, c = "3")"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given some nested lambda parameter argument
#[test]
fn given_some_nested_lambda_parameter_argument() {
    let code = r#"val foo =
    foo(
        "1",
        {
            bar(1,
                { "foobar" }, 3)
        },
        123
    )"#;
    let formattedcode = r#"val foo =
    foo(
        "1",
        {
            bar(
                1,
                { "foobar" },
                3
            )
        },
        123
    )"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (5, 17, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (6, 31, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (6, 32, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a parameter (after a multiline lambda parameter) which already does start on a new line
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn given_a_parameter_after_a_multiline_lambda_parameter_which_already_does_start_on_a_new_lin() {
    let code = r#"fun test(a: Any, b: (Any) -> Any, c: Any) {
    test(a = "1", b = {
        it.toString()
    },
    c = 123)
}"#;
    let formattedcode = r#"fun test(a: Any, b: (Any) -> Any, c: Any) {
    test(
        a = "1",
        b = {
            it.toString()
        },
        c = 123
    )
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 10, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (2, 19, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (5, 12, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function call with too many (eg more than 8) arguments > Given that arguments are on a single line but exceeding max line length
#[test]
fn given_a_function_call_with_too_many_eg_more_than_8_arguments_given_that_arguments_are_on_a() {
    let code = r#"// Max line length marker:      #
val foo = foo(1, 2, 3, 4, 5, 6, 7, 8, 9)"#;
    let t = lint(ID, code).set_max_line_length().prop("ignoreRuleParameterThreshold", "8");
    t.assert_no_violations();
}

/// Given a function call with too many (eg more than 8) arguments > Given that arguments are spread on multiple lines and not exceeding max line length
#[test]
fn given_a_function_call_with_too_many_eg_more_than_8_arguments_given_that_arguments_are_spre() {
    let code = r#"val foo = foo(
    1, 2, 3, 4,
    5, 6, 7, 8,
    9
)"#;
    let t = lint(ID, code).prop("ignoreRuleParameterThreshold", "8");
    t.assert_no_violations();
}

/// Given a function call with too many (eg more than 8) arguments > Given that arguments always have to be wrapped to a separate line
#[test]
fn given_a_function_call_with_too_many_eg_more_than_8_arguments_given_that_arguments_always_h() {
    let code = r#"val foo = foo(
    1, 2
)"#;
    let t = lint(ID, code).prop("ignoreRuleParameterThreshold", "unset");
    t.assert_violations(&[(2, 8, "Argument should be on a separate line (unless all arguments can fit a single line)")]);
}

/// Given multiline annotations with inner indents
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn given_multiline_annotations_with_inner_indents() {
    let code = r#"class A {
    fun f(@Annotation
        a: Any,
        @Annotation([
            "v1",
            "v2"
        ])
        b: Any,
        c: Any =
            false,
        @Annotation d: Any,
        @SingleLineAnnotation([1, 2])
        e: Any) {
    }
}"#;
    let formattedcode = r#"class A {
    fun f(@Annotation
        a: Any,
        @Annotation(
            [
                "v1",
                "v2"
            ]
        )
        b: Any,
        c: Any =
            false,
        @Annotation d: Any,
        @SingleLineAnnotation([1, 2])
        e: Any) {
    }
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 21, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (7, 10, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 927 - Allow inline block comment before argument
#[test]
fn issue_927_allow_inline_block_comment_before_argument() {
    let code = r#"fun main() {
    someMethod(
        /* firstName= */ "John",
        /* lastName= */ "Doe",
        /* age= */ 30
    )
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an if statement > Issue 929 - Given some if condition calling a function with indented parameters
#[test]
fn given_an_if_statement_issue_929_given_some_if_condition_calling_a_function_with_indented_p() {
    let code = r#"fun test(param1: Int, param2: Int) {
    if (listOfNotNull(
            param1
        ).isEmpty()
    ) {
        println(1)
    } else if (listOfNotNull(
            param2
        ).isEmpty()
    ) {
        println(2)
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an if statement > Issue 929 - Given some if condition calling a function with indented parameters (preceded by line break)
#[test]
fn given_an_if_statement_issue_929_given_some_if_condition_calling_a_function_with_indented_p_2() {
    let code = r#"fun test(param1: Int, param2: Int) {
    if (
        listOfNotNull(
            param1
        ).isEmpty()
    ) {
        println(1)
    } else if (
        listOfNotNull(
            param2
        ).isEmpty()
    ) {
        println(2)
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an if statement > Given some function call in the else branch
#[test]
fn given_an_if_statement_given_some_function_call_in_the_else_branch() {
    let code = r#"fun foo(i: Int, j: Int) = 1

fun test() {
    val x = if (true) 1 else foo(
        2,
        3
    )
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 929 - Given a when-statement with a function call
#[test]
fn issue_929_given_a_when_statement_with_a_function_call() {
    let code = r#"fun foo(i: Int) = true

fun test(i: Int) {
    when (foo(
        i
    )) {
        true -> println(1)
        false -> println(2)
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 929 - Given a while-statement with a function call
#[test]
fn issue_929_given_a_while_statement_with_a_function_call() {
    let code = r#"fun foo(i: Int) = true

fun test(i: Int) {
    while (foo(
            i
        )
    ) {
        println()
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 929 - Given a do-while-statement with a function call
#[test]
fn issue_929_given_a_do_while_statement_with_a_function_call() {
    let code = r#"fun foo(i: Int) = true

fun test(i: Int) {
    do {
        println()
    } while (foo(
            i
        )
    )
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given some multiline raw string literal (not containing a string template) which is exceeding the max line length then do not wrap
#[test]
fn given_some_multiline_raw_string_literal_not_containing_a_string_template_which_is_exceedin() {
    let code = r#"val foo1 = someMethod(
    """
    longtext longtext longtext longtext longtext longtext longtext longtext
    longtext longtext longtext longtext longtext longtext longtext longtext
    """.trimIndent()
)

val foo2 = someMethod("""stuff""")"#;
    let formattedcode = r#"val foo1 = someMethod(
    """
    longtext longtext longtext longtext longtext longtext longtext longtext
    longtext longtext longtext longtext longtext longtext longtext longtext
    """.trimIndent()
)

val foo2 = someMethod(
    """stuff"""
)"#;
    let t = lint(ID, code).max_line_length(33);
    t.assert_violations(&[
        (8, 23, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (8, 34, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some multiline raw string literal containing a string template and the the content of the string template exceeds the max line length then do wrap
#[test]
fn given_some_multiline_raw_string_literal_containing_a_string_template_and_the_the_content_o() {
    let code = r#"val foo = someMethod(
    """
    some text
    ${println("longtext longtext longtext longtext longtext longtext")}
    """.trimIndent()
)"#;
    let formattedcode = r#"val foo = someMethod(
    """
    some text
    ${println(
        "longtext longtext longtext longtext longtext longtext"
    )}
    """.trimIndent()
)"#;
    let t = lint(ID, code).max_line_length(65);
    t.assert_violations(&[
        (4, 15, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (4, 70, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some multiline raw string literal containing a string template not exceeding the max line length then do not wrap
#[test]
fn given_some_multiline_raw_string_literal_containing_a_string_template_not_exceeding_the_max() {
    let code = r#"fun foo() {
    json(
        """
        {
            "array": [
                ${function(arg1, arg2, arg3)}
            ]
        }
        """.trimIndent()
    )
}"#;
    let t = lint(ID, code).max_line_length(45);
    t.assert_no_violations();
}

/// Given a multiline dot qualified expression > Issue 1025 - Given an argument list after multiline dot qualified expression
#[test]
fn given_a_multiline_dot_qualified_expression_issue_1025_given_an_argument_list_after_multili() {
    let code = r#"private fun replaceLogger(deviceId: String, orgName: String) {
    val stateManager: StateManager = StateManager()
    stateManager
        .firebaseLogger(
            mode = 0,
            appInstanceIdentity = deviceId,
            org = orgName
        )
    }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline dot qualified expression > Issue 1025 - Given an argument list after dot qualified expression with assignment
#[test]
fn given_a_multiline_dot_qualified_expression_issue_1025_given_an_argument_list_after_dot_qua() {
    let code = r#"private fun replaceLogger(deviceId: String, orgName: String) {
    stateManager
        .firebaseLogger = Logging(
        mode = if (BuildConfig.DEBUG) Logging.Companion.LogDestination.DEV else Logging.Companion.LogDestination.PROD,
        appInstanceIdentity = deviceId,
        org = orgName
    )
    stateManager.firebaseLogger.tellTheCloudAboutMe()
    customisation.attachToFirebase(stateManager.firebaseLogger.appCloudPrefix)
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline dot qualified expression > Issue 1196 - Given an argument list after multiline dot qualified expression
#[test]
fn given_a_multiline_dot_qualified_expression_issue_1196_given_an_argument_list_after_multili() {
    let code = r#"class MyClass {
    private fun initCoilOkHttp() {
        Coil.setImageLoader(
            ImageLoader.Builder(this)
                .crossfade(true)
                .okHttpClient(
                    okHttpClient.newBuilder()
                        .cache(CoilUtils.createDefaultCache(this))
                        .build()
                )
                .build()
        )
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1025 - Given an argument list after multiline type argument list
#[test]
fn issue_1025_given_an_argument_list_after_multiline_type_argument_list() {
    let code = r#"fun test() {
    generic<
        Int,
        Int>(
        1,
        2
    )
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1081 - Given 
#[test]
fn issue_1081_given() {
    let code = r#"package com.foo

class MyClass() {
    private fun doSomething() {
        if (d == 0 || e == 0f) {
            c.ee(hh, d, d, yy)
        } else {
            foo.blah()
            val dr = t - u
            val xx = -gg(dr) * rr(2f * d, dr.hh)
            foo.bar(
                dd,
                g - d
            )
            foo.baz(
                a.b, a.c - d
            )
            foo.biz(
                a.b, a.c - d,
                a.b, a.c,
                a.b + d, a.c
            )
            foo.baz(
                a.x - d, a.c
            )
            foo.biz(
                a.x - d, a.c,
                a.x, a.c,
                a.x, a.c - d
            )
            foo.baz(
                a.x, a.j + d
            )
        }
    }
}"#;
    let formattedcode = r#"package com.foo

class MyClass() {
    private fun doSomething() {
        if (d == 0 || e == 0f) {
            c.ee(hh, d, d, yy)
        } else {
            foo.blah()
            val dr = t - u
            val xx = -gg(dr) * rr(2f * d, dr.hh)
            foo.bar(
                dd,
                g - d
            )
            foo.baz(
                a.b,
                a.c - d
            )
            foo.biz(
                a.b,
                a.c - d,
                a.b,
                a.c,
                a.b + d,
                a.c
            )
            foo.baz(
                a.x - d,
                a.c
            )
            foo.biz(
                a.x - d,
                a.c,
                a.x,
                a.c,
                a.x,
                a.c - d
            )
            foo.baz(
                a.x,
                a.j + d
            )
        }
    }
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (16, 22, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (19, 22, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (20, 22, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (21, 26, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (24, 26, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (27, 26, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (28, 22, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (29, 22, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (32, 22, "Argument should be on a separate line (unless all arguments can fit a single line)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1112 - Given an argument list in lambda in dot qualified expression
#[test]
fn issue_1112_given_an_argument_list_in_lambda_in_dot_qualified_expression() {
    let code = r#"fun main() {
    listOf(1, 2, 3).map {
        println(
            it
        )
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1198 - Given a parameter list with assignment and no dot qualified expression
#[test]
fn issue_1198_given_a_parameter_list_with_assignment_and_no_dot_qualified_expression() {
    let code = r#"fun foo() {
    tasks.test {
        systemProperties = mutableMapOf(
            "junit.jupiter.displayname.generator.default" to
                "org.junit.jupiter.api.DisplayNameGenerator\$ReplaceUnderscores",

            "junit.jupiter.execution.parallel.enabled" to
                doParallelTesting.toString() as Any,
            "junit.jupiter.execution.parallel.mode.default" to
                "concurrent",
            "junit.jupiter.execution.parallel.mode.classes.default" to
                "concurrent"
        )
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1643 - do not wrap arguments if after wrapping rule the max line is no longer exceeded
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn issue_1643_do_not_wrap_arguments_if_after_wrapping_rule_the_max_line_is_no_longer_exceeded() {
    let code = r#"// Max line length marker:                                                   #
class Bar1 {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        fooooooooooooo("fooooooooooooooooooooooooooooooooooooooooooooo", true)
    }
}
class Bar2 {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy { fooooooooooooo("fooooooooooooooooooooooooooooooooooooooooooooo", true) }
}"#;
    let formattedcode = r#"// Max line length marker:                                                   #
class Bar1 {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        fooooooooooooo("fooooooooooooooooooooooooooooooooooooooooooooo", true)
    }
}
class Bar2 {
    val barrrrrrrrrrrrrrrrrrrrrrrrrrrrrrr by lazy {
        fooooooooooooo("fooooooooooooooooooooooooooooooooooooooooooooo", true)
    }
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (8, 68, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (8, 118, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (8, 122, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a property assignment with a binary expression for which the left hand side operator is a function call then binary expression wrapping takes precedence
#[test]
#[ignore = "autocorrect expectation includes other rules' formatting"]
fn given_a_property_assignment_with_a_binary_expression_for_which_the_left_hand_side_operator() {
    let code = r#"// Max line length marker:         #
val foo1 = foobar(foo * bar) + "foo"
val foo2 = foobar(foo * bar) + "fooo"
val foo3 = foobar("fooooooo", bar) + "foo"
val foo4 = foobar("foooooooo", bar) + "foo"
val foo5 = foobar("fooooooooo", bar) + "foo"
val foo6 = foobar("foooo", foo * bar) + "foo"
val foo7 = foobar("fooooooooooo", foo * bar) + "foo""#;
    let formattedcode = r#"// Max line length marker:         #
val foo1 = foobar(foo * bar) + "foo"
val foo2 =
    foobar(foo * bar) + "fooo"
val foo3 =
    foobar("fooooooo", bar) + "foo"
val foo4 =
    foobar("foooooooo", bar) + "foo"
val foo5 =
    foobar("fooooooooo", bar) +
        "foo"
val foo6 =
    foobar("foooo", foo * bar) +
        "foo"
val foo7 =
    foobar(
        "fooooooooooo",
        foo * bar
    ) +
        "foo""#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_formatted(formattedcode);
}

/// Issue 2462 - Given a call expression with value argument list inside a binary expression, then first wrap the binary expression
#[test]
fn issue_2462_given_a_call_expression_with_value_argument_list_inside_a_binary_expression_the() {
    let code = r#"// Max line length marker:                 #
fun foo() {
    every { foo.bar(bazbazbazbazbazbazbazbazbaz) } returns bar
}"#;
    let formattedcode = r#"// Max line length marker:                 #
fun foo() {
    every {
        foo.bar(bazbazbazbazbazbazbazbazbaz)
    } returns bar
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 21, "Argument should be on a separate line (unless all arguments can fit a single line)"),
        (3, 48, "Missing newline before \")\""),
    ]);
}

/// Issue 2499 - Given a function signature with expression body starting on same line as function signature then do not throw exception
#[test]
fn issue_2499_given_a_function_signature_with_expression_body_starting_on_same_line_as_functi() {
    let code = r#"fun foo(): List<Int> = listOf(
    1,
) + listOf(2).map { it }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2450 - Given a statement followed by an EOL comment that causes the max line length to be exceeded then only report a violation via max-line-length rule
#[test]
fn issue_2450_given_a_statement_followed_by_an_eol_comment_that_causes_the_max_line_length_to() {
    let code = r#"// Max line length marker:                 #
val foo = Bar.builder().baz(0).build() // long comment at the end of the line regarding baz"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
    let t = lint(ID, code).set_max_line_length();
}

}
