//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ChainWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper ChainWrapping.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree, TokenSet};

use super::common::{emit_with_fix, insert_at, remove, upsert_whitespace_after, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ChainWrapping",
            rule_set: RULE_SET,
            description: "Checks if condition chaining is wrapped right",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ChainWrapping { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

const SAME_LINE_TOKENS: TokenSet = TokenSet::new(&[MUL, DIV, PERC, ANDAND, OROR]);
const PREFIX_TOKENS: TokenSet = TokenSet::new(&[PLUS, MINUS]);
const NEXT_LINE_TOKENS: TokenSet = TokenSet::new(&[DOT, SAFE_ACCESS, ELVIS]);

/// `KtTokens.OPERATIONS`.
const OPERATIONS: TokenSet = TokenSet::new(&[
    AS_KEYWORD, AS_SAFE, IS_KEYWORD, IN_KEYWORD, DOT, PLUSPLUS, MINUSMINUS, EXCLEXCL, MUL, PLUS, MINUS, EXCL, DIV, PERC,
    LT, GT, LTEQ, GTEQ, EQEQEQ, EXCLEQEQEQ, EQEQ, EXCLEQ, ANDAND, OROR, SAFE_ACCESS, ERROR_SAFE_ACCESS, ELVIS, RANGE,
    RANGE_UNTIL, EQ, MULTEQ, DIVEQ, PERCEQ, PLUSEQ, MINUSEQ, NOT_IN, NOT_IS, IDENTIFIER,
]);

struct ChainWrapping {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for ChainWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        // The visited nodes are tokens; comments are single tokens in this tree, so
        // `isPartOfComment20` never holds for them.
        for kind in [DOT, SAFE_ACCESS, ELVIS] {
            for &node in ctx.nodes(kind) {
                self.visit_next_line_token(ctx, node);
            }
        }
        for kind in [MUL, DIV, PERC, ANDAND, OROR, PLUS, MINUS] {
            for &node in ctx.nodes(kind) {
                self.visit_same_line_token(ctx, node, kind);
            }
        }
    }
}

impl ChainWrapping {
    fn visit_next_line_token(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        debug_assert!(NEXT_LINE_TOKENS.contains(tree.kind(node)));
        let Some(next_leaf) = tree.kt_next_code_leaf(node).and_then(|l| tree.kt_prev_leaf(l)) else {
            return;
        };
        if !tree.is_white_space_with_newline(next_leaf) || is_elvis_operator_and_comment(tree, node) {
            return;
        }
        let text = tree.node_text(node);
        emit_with_fix(ctx, node, tree.start(node), format!("Line must not end with \"{text}\""), || {
            if tree.kind(node) == ELVIS {
                vec![
                    upsert_whitespace_before(tree, node, self.indent_config.child_indent_of(tree, node)),
                    upsert_whitespace_after(tree, node, " "),
                ]
            } else {
                // node.remove(); nextLeaf.rawInsertAfterMe(node)
                vec![remove(tree, node), insert_at(tree.end(next_leaf), text)]
            }
        });
    }

    fn visit_same_line_token(&self, ctx: &mut FileContext<'_>, node: NodeId, kind: SyntaxKind) {
        let tree = ctx.tree;
        debug_assert!(SAME_LINE_TOKENS.contains(kind) || PREFIX_TOKENS.contains(kind));
        let prev_leaf = tree.kt_prev_leaf(node);
        if is_part_of_spread(tree, node) {
            // Allow:
            //    fn(
            //        *typedArray<...>()
            //    )
            return;
        }
        if PREFIX_TOKENS.contains(kind) && is_in_prefix_position(tree, node) {
            // Allow:
            //    fn(
            //        -42
            //    )
            return;
        }
        let Some(prev_leaf) = prev_leaf.filter(|p| tree.is_white_space_with_newline(*p)) else {
            return;
        };
        let text = tree.node_text(node);
        emit_with_fix(ctx, node, tree.start(node), format!("Line must not begin with \"{text}\""), || {
            self.fix_same_line_token(tree, node, prev_leaf)
        });
    }

    /// Text edits equivalent to the tree rewrite of ktlint: the operator (reference) is moved to
    /// the end of the previous code, followed by the original whitespace / comments.
    fn fix_same_line_token(&self, tree: &SyntaxTree, node: NodeId, prev_leaf: NodeId) -> Vec<Edit> {
        let next_leaf = tree.kt_next_leaf(node);
        let white_space_to_be_deleted = match next_leaf {
            Some(n) if tree.is_white_space_with_newline(n) => Some(prev_leaf),
            Some(n) if tree.is_white_space_without_newline(n) => Some(n),
            _ => None,
        };
        let mut edits = Vec::new();
        let parent = tree.parent(node);
        if let Some(parent) = parent.filter(|p| tree.kind(*p) == OPERATION_REFERENCE) {
            // Insert before `parent.prevCodeSibling.nextSibling`, i.e. directly after the preceding code
            // sibling, preceded by a single space.
            let Some(anchor) = tree.prev_code_sibling(parent) else {
                return Vec::new();
            };
            let mut moved = String::from(" ");
            moved.push_str(tree.node_text(parent));
            edits.push(insert_at(tree.end(anchor), moved));
            edits.push(remove(tree, parent));
        } else {
            let Some(insertion_point) = tree.kt_prev_code_leaf(prev_leaf) else {
                return Vec::new();
            };
            let mut moved = String::from(" ");
            moved.push_str(tree.node_text(node));
            edits.push(insert_at(tree.end(insertion_point), moved));
            edits.push(remove(tree, node));
        }
        if let Some(ws) = white_space_to_be_deleted {
            edits.push(remove(tree, ws));
        }
        edits
    }
}

fn is_part_of_spread(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == MUL
        && tree.kt_prev_code_leaf(node).is_some_and(|leaf| {
            let t = tree.kind(leaf);
            t == LPAR || t == COMMA || t == LBRACE || t == ELSE_KEYWORD || OPERATIONS.contains(t)
        })
}

fn is_in_prefix_position(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).and_then(|p| tree.parent(p)).is_some_and(|gp| tree.kind(gp) == PREFIX_EXPRESSION)
}

/// `isElvisOperatorAndComment`: the leaf after the elvis is a whitespace without newline or a comment.
fn is_elvis_operator_and_comment(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == ELVIS
        && tree
            .leaves_after(node)
            .next()
            .is_some_and(|l| tree.is_white_space_without_newline(l) || tree.is_part_of_comment(l))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ChainWrappingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "ChainWrapping";

    /// Given some method chain which is incorrectly wrapped
    #[test]
    fn given_some_method_chain_which_is_incorrectly_wrapped() {
        let code = r#"val foo = listOf(1, 2, 3).
    filter { it > 2 }!!.
    takeIf { it.count() > 100 }?.
    sum()"#;
        let formattedcode = r#"val foo = listOf(1, 2, 3)
    .filter { it > 2 }!!
    .takeIf { it.count() > 100 }
    ?.sum()"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 26, "Line must not end with \".\""),
            (2, 24, "Line must not end with \".\""),
            (3, 32, "Line must not end with \"?.\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a newline after an elvis operator
    #[test]
    fn given_a_newline_after_an_elvis_operator() {
        let code = r#"val foobar = foo() ?:
    bar"#;
        let formattedcode = r#"val foobar = foo()
    ?: bar"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 20, "Line must not end with \"?:\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a newline after an plus operator
    #[test]
    fn given_a_newline_after_an_plus_operator() {
        let code = r#"val foo = 1 +
    2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a newline before an logical operator
    #[test]
    fn given_a_newline_before_an_logical_operator() {
        let code = r#"val foo1 = true
    && false
val foo2 = ("bar" == "Bar")
    || ("bar" == "bar")"#;
        let formattedcode = r#"val foo1 = true &&
    false
val foo2 = ("bar" == "Bar") ||
    ("bar" == "bar")"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 5, "Line must not begin with \"&&\""),
            (4, 5, "Line must not begin with \"||\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an expression containing a negative number > Given a newline after an plus operator
    #[test]
    fn given_an_expression_containing_a_negative_number_given_a_newline_after_an_plus_operator() {
        let code = r#"val foo = 1 +
    -2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an expression containing a negative number > Given a negative number in when condition
    #[test]
    fn given_an_expression_containing_a_negative_number_given_a_negative_number_in_when_condition() {
        let code = r#"fun foo() = 1
val foo = when (foo()) {
    -1 -> "a"
    0 -> "b"
    else -> "c"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an expression containing a negative number > Given a negative number in if-condition
    #[test]
    fn given_an_expression_containing_a_negative_number_given_a_negative_number_in_if_condition() {
        let code = r#"fun foo() {
    if (
      -3 == foo()
    ) {}
    if (
      // comment
      -3 == foo()
    ) {}
    if (
      /* comment */
      -3 == foo()
    ) {}
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an expression containing a negative number > Given a negative number in result of if-condition
    #[test]
    fn given_an_expression_containing_a_negative_number_given_a_negative_number_in_result_of_if_c() {
        let code = r#"val foo =
    if (foo())
        -1
    else
        -2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an expression containing a negative number > Given a negative number in try catch
    #[test]
    fn given_an_expression_containing_a_negative_number_given_a_negative_number_in_try_catch() {
        let code = r#"val foo =
    try {
      foo()
      -1
    } catch(e: Exception) {
      -2
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an expression containing a negative number > Given a negative number in a boolean expression
    #[test]
    fn given_an_expression_containing_a_negative_number_given_a_negative_number_in_a_boolean_expr() {
        let code = r#"val foo1 =
    -2 >
    (2 + 2)
val foo2 =
    (2 + 2) >
    -2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// PR 193 - Given comment in chained command
    #[test]
    fn pr_193_given_comment_in_chained_command() {
        let code = r#"fun main() {
    var x = false // comment
        && false
    x = false
        /* comment */
        // comment
        && false
    var y = false. // comment
        call()
    y = false.
        // comment
        call()
    y = false. // comment
        /* comment */
        call()
}"#;
        let formattedcode = r#"fun main() {
    var x = false && // comment
        false
    x = false &&
        /* comment */
        // comment
        false
    var y = false // comment
        .call()
    y = false
        // comment
        .call()
    y = false // comment
        /* comment */
        .call()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Line must not begin with \"&&\""),
            (7, 9, "Line must not begin with \"&&\""),
            (8, 18, "Line must not end with \".\""),
            (10, 14, "Line must not end with \".\""),
            (13, 14, "Line must not end with \".\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1055 - lint elvis operator and comment
    #[test]
    fn issue_1055_lint_elvis_operator_and_comment() {
        let code = r#"fun test(): Int {
    val foo = foo()
        ?: // Comment
        return bar()
    return baz()
}

fun foo(): Int? = null
fun bar(): Int = 1
fun baz(): Int = 2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 1130 - format when conditions
    #[test]
    fn issue_1130_format_when_conditions() {
        let code = r#"fun test(foo: String?, bar: String?, baz: String?) {
    when {
        foo != null &&
            bar != null
            && baz != null -> {
        }
        else -> {
        }
    }
}"#;
        let formattedcode = r#"fun test(foo: String?, bar: String?, baz: String?) {
    when {
        foo != null &&
            bar != null &&
            baz != null -> {
        }
        else -> {
        }
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(5, 13, "Line must not begin with \"&&\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2297 - Given an && starting on new line should not result in malformed AST which causes NPE in multiline-expression rule > No EOL comment on previous line
    #[test]
    fn issue_2297_given_an_starting_on_new_line_should_not_result_in_malformed_ast_which_causes_n() {
        let code = r#"fun foo(): Boolean {
    return true
            &&
        columns.all { col ->
            false
        }
}"#;
        let formattedcode = r#"fun foo(): Boolean {
    return true &&
        columns.all { col ->
            false
        }
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[(3, 13, "Line must not begin with \"&&\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2297 - Given an && starting on new line should not result in malformed AST which causes NPE in multiline-expression rule > EOL comment on previous line
    #[test]
    fn issue_2297_given_an_starting_on_new_line_should_not_result_in_malformed_ast_which_causes_n_2() {
        let code = r#"fun foo(): Boolean {
    return true // some comment
            &&
        columns.all { col ->
            false
        }
}"#;
        let formattedcode = r#"fun foo(): Boolean {
    return true && // some comment
        columns.all { col ->
            false
        }
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[(3, 13, "Line must not begin with \"&&\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a spread operator starting on a new line
    #[test]
    fn given_a_spread_operator_starting_on_a_new_line() {
        let code = r#"val foo = foo(
    *bar,
)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }


}
