//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MultiLineIfElseRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper MultiLineIfElse.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, insert_at, replace, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultiLineIfElse",
            rule_set: RULE_SET,
            description: "Detects multiline if-else statements without braces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(MultiLineIfElse { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct MultiLineIfElse {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for MultiLineIfElse {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for kind in [THEN, ELSE] {
            for &node in ctx.nodes(kind) {
                let Some(first_child) = missing_braces(tree, node) else { continue };
                let indent_config = &self.indent_config;
                emit_with_fix(ctx, node, tree.start(first_child), "Missing { ... }", || {
                    let fallback = preceding_wrapped_then_indent(tree, node, |then| missing_braces(tree, then).is_some());
                    wrap_in_block(tree, node, [RPAR, ELSE_KEYWORD], indent_config, kind == THEN, fallback)
                });
            }
        }
    }
}

/// The checks of `beforeVisitChildNodes` for a THEN/ELSE `node`; returns the node's first child
/// (the reported element) when braces are missing.
fn missing_braces(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    let first_child = tree.first_child(node);
    let first_kind = first_child.map(|c| tree.kind(c));
    // Ignore when already wrapped in a block
    if first_kind == Some(BLOCK) {
        return None;
    }
    if tree.kind(node) == ELSE
        && matches!(first_kind, Some(BINARY_EXPRESSION | DOT_QUALIFIED_EXPRESSION))
        && first_child.and_then(|c| tree.first_child(c)).is_some_and(|c| tree.kind(c) == IF)
    {
        // Allow `} else { .. } ?: "something-else"` and `} else { .. }.plus("foo")`
        return None;
    }
    // `node.prevSibling20!!`: a THEN/ELSE always follows another child of the IF.
    let prev = tree.prev_sibling(node)?;
    if !tree.text_contains(prev, '\n') {
        // if block with an empty 'then' block
        let first_kind = first_kind?;
        if first_kind == IF {
            // Allow single line for: else if (...)
            return None;
        }
        let parent = tree.parent(node);
        if parent.is_some_and(|p| !tree.text_contains(p, '\n')) {
            // Allow simple single line if statements, except a nested if-else-if on a single line.
            let grand_parent = parent.and_then(|p| tree.parent(p));
            if !grand_parent.is_some_and(|g| tree.kind(g) == ELSE) {
                return None;
            }
        }
    }
    // ktlint dereferences `node.firstChildNode` here; an empty branch preceded by a newline
    // would make ktlint throw, so it is skipped.
    first_child
}

/// For an ELSE `node` whose sibling THEN is wrapped in a block earlier in the same (ktlint)
/// traversal: the indent of the `}` inserted for that THEN, which is the closest indent before
/// the ELSE once the THEN has been rewritten.
pub(super) fn preceding_wrapped_then_indent(
    tree: &SyntaxTree,
    node: NodeId,
    is_wrapped: impl Fn(NodeId) -> bool,
) -> Option<&str> {
    if tree.kind(node) != ELSE {
        return None;
    }
    let then = tree.parent(node).and_then(|p| tree.find_child(p, THEN))?;
    if !is_wrapped(then) {
        return None;
    }
    let first_prev = tree.leaves_before(then).take_while(|l| tree.kind(*l) != RPAR).last();
    Some(tree.kt_indent_without_newline(first_prev.unwrap_or(then)))
}

/// Text-edit translation of the `autocorrect` shared by MultiLineIfElseRule, IfElseBracingRule
/// and MultilineLoopRule: wraps the content of `node` (a THEN, ELSE or loop BODY) in a block.
///
/// - `prevLeaves`: the leaves between the preceding `stop` token and `node`. The first one, when
///   whitespace, is replaced by a single space; the others (comments) move into the block.
/// - `nextLeaves`: the comments (and whitespace between them) on the same line after `node`;
///   they move into the block.
/// - The block is `{` + child indent + moved prev leaves + content + moved next leaves + indent
///   + `}` (only `{` + moved leaves + `}` for an empty `node`).
/// - With `upsert_next`, the whitespace before the next non-comment sibling is set to a space
///   (`else` / `while` continue on the line of the inserted `}`).
pub(super) fn wrap_in_block(
    tree: &SyntaxTree,
    node: NodeId,
    stop: [SyntaxKind; 2],
    indent_config: &IndentConfig,
    upsert_next: bool,
    fallback_indent: Option<&str>,
) -> Vec<Edit> {
    let text = tree.text();
    let mut prev_leaves: Vec<NodeId> = tree.leaves_before(node).take_while(|l| !stop.contains(&tree.kind(*l))).collect();
    prev_leaves.reverse();
    let mut next_leaves: Vec<NodeId> = tree
        .leaves_after(node)
        .take_while(|l| tree.is_white_space_without_newline(*l) || tree.is_part_of_comment(*l))
        .collect();
    while next_leaves.last().is_some_and(|l| tree.is_white_space_without_newline(*l)) {
        next_leaves.pop();
    }
    let first_is_ws = prev_leaves.first().is_some_and(|l| tree.is_white_space(*l));
    // Number of leading whitespace leaves (`dropWhile { it.isWhiteSpace20 }`): they stay in place.
    let n_leading_ws = prev_leaves.iter().take_while(|l| tree.is_white_space(**l)).count();

    let start = prev_leaves.first().map_or(tree.start(node), |l| tree.start(*l));
    let end = next_leaves.last().map_or(tree.end(node), |l| tree.end(*l));

    let mut s = String::new();
    for (i, &l) in prev_leaves[..n_leading_ws].iter().enumerate() {
        if i == 0 {
            s.push(' ');
        } else {
            s.push_str(tree.node_text(l));
        }
    }
    s.push('{');
    let has_content = tree.first_child(node).is_some();
    if has_content {
        // `childIndentOf(node)` is evaluated after the first whitespace became " " but before the
        // other prev leaves moved into the block.
        let skip = usize::from(first_is_ws);
        let indent_before = prev_leaves[skip..]
            .iter()
            .rev()
            .filter(|l| tree.is_white_space(**l))
            .find_map(|l| tree.node_text(*l).rfind('\n').map(|i| &tree.node_text(*l)[i + 1..]))
            .or(fallback_indent)
            .unwrap_or_else(|| tree.kt_indent_without_newline(prev_leaves.first().copied().unwrap_or(node)));
        s.push('\n');
        s.push_str(indent_before);
        s.push_str(indent_config.indent());
    }
    if let Some(&first_moved) = prev_leaves.get(n_leading_ws) {
        s.push_str(&text[tree.start(first_moved) as usize..tree.start(node) as usize]);
    }
    s.push_str(tree.node_text(node));
    s.push_str(&text[tree.end(node) as usize..end as usize]);
    if has_content {
        // `node.indent20` after all prev leaves except the leading whitespace moved into `node`.
        s.push('\n');
        s.push_str(
            fallback_indent.unwrap_or_else(|| tree.kt_indent_without_newline(prev_leaves.first().copied().unwrap_or(node))),
        );
    }
    s.push('}');
    let mut edits = vec![Edit { start, end, replacement: s }];

    if upsert_next {
        // `node.nextSibling { !it.isPartOfComment20 }?.upsertWhitespaceBeforeMe(" ")` after the
        // next leaves were moved into the block.
        let next = tree.next_sibling_matching(node, |c| !tree.is_part_of_comment(c) && tree.start(c) >= end);
        match next {
            Some(n) if tree.is_white_space(n) => edits.push(replace(tree, n, " ")),
            Some(n) => edits.push(insert_at(tree.start(n), " ")),
            None => {}
        }
    }
    edits
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MultiLineIfElseRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "MultiLineIfElse";

    /// `isFormattedAs` for nested branches: ktlint rewrites outer and inner branches in one
    /// traversal; the overlapping text edits are applied by re-running the rule until stable.
    fn assert_formatted_nested(code: &str, expected: &str) {
        let mut s = code.to_owned();
        loop {
            let next = lint(ID, &s).format();
            if next == s {
                break;
            }
            s = next;
        }
        assert_eq!(s, expected);
    }

    /// Given an if-statement with curly braces on single line
    #[test]
    fn given_an_if_statement_with_curly_braces_on_single_line() {
        let code = r#"fun foo() {
    if (true) { return 0 }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if-else-statement with curly braces on single line
    #[test]
    fn given_an_if_else_statement_with_curly_braces_on_single_line() {
        let code = r#"val foo = if (true) { return 0 } else {return 1}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if-statement without curly braces on single line
    #[test]
    fn given_an_if_statement_without_curly_braces_on_single_line() {
        let code = r#"fun foo() {
    if (true) return 0
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if-else-statement without curly braces on single line
    #[test]
    fn given_an_if_else_statement_without_curly_braces_on_single_line() {
        let code = r#"val foo = if (true) return 0 else return 1"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline if-statement with curly braces
    #[test]
    fn given_a_multiline_if_statement_with_curly_braces() {
        let code = r#"fun foo() {
    if (true) {
        return 0
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline if-else-statement with curly braces
    #[test]
    fn given_a_multiline_if_else_statement_with_curly_braces() {
        let code = r#"val foo =
    if (true) {
        return 0
    } else {
        return 1
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a multiline if-statement without curly braces
    #[test]
    fn given_a_multiline_if_statement_without_curly_braces() {
        let code = r#"fun foo() {
    if (true)
        return 0
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        return 0
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 9, "Missing { ... }")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a multiline if-else-statement without curly braces
    #[test]
    fn given_a_multiline_if_else_statement_without_curly_braces() {
        let code = r#"val foo =
    if (true)
        return 0
    else
        return 1"#;
        let formattedcode = r#"val foo =
    if (true) {
        return 0
    } else {
        return 1
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (5, 9, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 727 - Given a multiline if-else-statement with multiple conditions without curly braces
    #[test]
    fn issue_727_given_a_multiline_if_else_statement_with_multiple_conditions_without_curly_brace() {
        let code = r#"val foo =
    if (false ||
        true
    )
        return 0
    else
        return 1"#;
        let formattedcode = r#"val foo =
    if (false ||
        true
    ) {
        return 0
    } else {
        return 1
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 9, "Missing { ... }"),
            (7, 9, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 727 - Given a multiline if-else-if-statement without curly braces
    #[test]
    fn issue_727_given_a_multiline_if_else_if_statement_without_curly_braces() {
        let code = r#"val foo =
    if (true)
        return 0
    else if (false)
        return 1
    else
        return 2"#;
        let formattedcode = r#"val foo =
    if (true) {
        return 0
    } else if (false) {
        return 1
    } else {
        return 2
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (5, 9, "Missing { ... }"),
            (7, 9, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 727 - Given a deep nested if-else-if-statement without curly braces
    #[test]
    fn issue_727_given_a_deep_nested_if_else_if_statement_without_curly_braces() {
        let code = r#"fun main() {
    if (outerCondition1)
        if (innerCondition1)
            if (innerCondition11)
                return 0
            else if (innerCondition12)
                return 12
            else if (innerCondition13)
                return 13
            else
                return 14
        else if (innerCondition44)
            return 1
        else {
            return 16
        }
    else if (outerCondition2)
        if (innerCondition2)
            return 2
        else if (innerCondition3)
            return 3
        else
            return 4
    else
        if (innerCondition4)
            return 5
        else
            return -1
}"#;
        let formattedcode = r#"fun main() {
    if (outerCondition1) {
        if (innerCondition1) {
            if (innerCondition11) {
                return 0
            } else if (innerCondition12) {
                return 12
            } else if (innerCondition13) {
                return 13
            } else {
                return 14
            }
        } else if (innerCondition44) {
            return 1
        } else {
            return 16
        }
    } else if (outerCondition2) {
        if (innerCondition2) {
            return 2
        } else if (innerCondition3) {
            return 3
        } else {
            return 4
        }
    } else {
        if (innerCondition4) {
            return 5
        } else {
            return -1
        }
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (4, 13, "Missing { ... }"),
            (5, 17, "Missing { ... }"),
            (7, 17, "Missing { ... }"),
            (9, 17, "Missing { ... }"),
            (11, 17, "Missing { ... }"),
            (13, 13, "Missing { ... }"),
            (18, 9, "Missing { ... }"),
            (19, 13, "Missing { ... }"),
            (21, 13, "Missing { ... }"),
            (23, 13, "Missing { ... }"),
            (25, 9, "Missing { ... }"),
            (26, 13, "Missing { ... }"),
            (28, 13, "Missing { ... }"),
        ]);
        assert_formatted_nested(code, formattedcode);
    }

    /// Given an if-statement preceded by a blank line then do no add redundant blank lines
    #[test]
    fn given_an_if_statement_preceded_by_a_blank_line_then_do_no_add_redundant_blank_lines() {
        let code = r#"fun test(): Int {
    val b = foo()

    if (b)
        return 1
    else
        return 2
}"#;
        let formattedcode = r#"fun test(): Int {
    val b = foo()

    if (b) {
        return 1
    } else {
        return 2
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 9, "Missing { ... }"),
            (7, 9, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an return-if-statement
    #[test]
    fn given_an_return_if_statement() {
        let code = r#"fun test(i: Int, j: Int): Int {
    return if (i == 1)
        if (j == 1)
            1
        else
            2
    else if (i == 2)
        if (j == 1)
            3
        else
            4
    else
        if (j == 1)
            5
        else
            6
}"#;
        let formattedcode = r#"fun test(i: Int, j: Int): Int {
    return if (i == 1) {
        if (j == 1) {
            1
        } else {
            2
        }
    } else if (i == 2) {
        if (j == 1) {
            3
        } else {
            4
        }
    } else {
        if (j == 1) {
            5
        } else {
            6
        }
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (4, 13, "Missing { ... }"),
            (6, 13, "Missing { ... }"),
            (8, 9, "Missing { ... }"),
            (9, 13, "Missing { ... }"),
            (11, 13, "Missing { ... }"),
            (13, 9, "Missing { ... }"),
            (14, 13, "Missing { ... }"),
            (16, 13, "Missing { ... }"),
        ]);
        assert_formatted_nested(code, formattedcode);
    }

    /// Given an if-statement inside a lambda
    #[test]
    fn given_an_if_statement_inside_a_lambda() {
        let code = r#"fun test(s: String?): Int {
    val i = s.let {
        if (it == "")
            1
        else
            2
    } ?: 0
    return i
}"#;
        let formattedcode = r#"fun test(s: String?): Int {
    val i = s.let {
        if (it == "") {
            1
        } else {
            2
        }
    } ?: 0
    return i
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 13, "Missing { ... }"),
            (6, 13, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 945 - Given an if-statement without curly brace and EOL-comments in the branches before actual result of branch
    #[test]
    fn issue_945_given_an_if_statement_without_curly_brace_and_eol_comments_in_the_branches_befor() {
        let code = r#"fun test() {
    val s = if (x > 0)
    // comment1
        "a"
    else
    // comment2
        "b"
}"#;
        let formattedcode = r#"fun test() {
    val s = if (x > 0) {
        // comment1
        "a"
    } else {
        // comment2
        "b"
    }
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 9, "Missing { ... }"),
            (7, 9, "Missing { ... }"),
        ]);
        // The expected format relies on the additional IndentationRule.
        let _ = formattedcode;
    }

    /// Issue 945 - Given an if-statement without curly brace and EOL-comments in the branches on same line as result of branch
    #[test]
    fn issue_945_given_an_if_statement_without_curly_brace_and_eol_comments_in_the_branches_on_sa() {
        let code = r#"fun test() {
    val s = if (x > 0)
        "a" // comment1
    else
        "b" // comment2
}"#;
        let formattedcode = r#"fun test() {
    val s = if (x > 0) {
        "a" // comment1
    } else {
        "b" // comment2
    }
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (5, 9, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1079 - Given an if-statement without curly braces a function call argument
    #[test]
    fn issue_1079_given_an_if_statement_without_curly_braces_a_function_call_argument() {
        let code = r#"fun foo(x: Int, y: Int, z: Int) {}
fun test(a: Int, b: Int, c: Int, d: Int, bar: Boolean) {
    foo(
        a,
        if (bar) b else
            c,
        d
    )
}"#;
        let formattedcode = r#"fun foo(x: Int, y: Int, z: Int) {}
fun test(a: Int, b: Int, c: Int, d: Int, bar: Boolean) {
    foo(
        a,
        if (bar) {
            b
        } else {
            c
        },
        d
    )
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 18, "Missing { ... }"),
            (6, 13, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1560 - Given an if statement with else keyword on same line as true branch
    #[test]
    fn issue_1560_given_an_if_statement_with_else_keyword_on_same_line_as_true_branch() {
        let code = r#"fun foo() = if (bar())
    "a" else
    "b""#;
        let formattedcode = r#"fun foo() = if (bar()) {
    "a"
} else {
    "b"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 5, "Missing { ... }"),
            (3, 5, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 828 - Given an if statement with multiline statement starting on same line as if
    #[test]
    fn issue_828_given_an_if_statement_with_multiline_statement_starting_on_same_line_as_if() {
        let code = r#"fun foo() {
    if (true) 50
      .toString()
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        50
            .toString()
    }
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[(2, 15, "Missing { ... }")]);
        // The expected format relies on the additional IndentationRule.
        let _ = formattedcode;
    }

    /// Issue 828 - Given an if statement with simple branches but the else branch is on a separate line
    #[test]
    fn issue_828_given_an_if_statement_with_simple_branches_but_the_else_branch_is_on_a_separate() {
        let code = r#"fun foo() {
    if (true) 50
    else 55
}"#;
        let formattedcode = r#"fun foo() {
    if (true) {
        50
    } else {
        55
    }
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 15, "Missing { ... }"),
            (3, 10, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1904 - Given an nested if else statement followed by an elvis operator
    #[test]
    fn issue_1904_given_an_nested_if_else_statement_followed_by_an_elvis_operator() {
        let code = r#"val foo1 = if (bar1) {
    "bar1"
} else {
    null
} ?: "something-else"

val foo2 = if (bar1) {
    "bar1"
} else if (bar2) {
    null
} else {
    null
} ?: "something-else""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2057 - Given an else condition with single line binary expression
    #[test]
    fn issue_2057_given_an_else_condition_with_single_line_binary_expression() {
        let code = r#"val foo = if (bar1) {
    "bar1"
} else bar2 ?: "something-else""#;
        let formattedcode = r#"val foo = if (bar1) {
    "bar1"
} else {
    bar2 ?: "something-else"
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 8, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1904 - Given an nested if else statement and else which is part of a dot qualified expression
    #[test]
    fn issue_1904_given_an_nested_if_else_statement_and_else_which_is_part_of_a_dot_qualified_exp() {
        let code = r#"val foo1 = if (bar1) {
    "bar1"
} else {
    "bar2"
}.plus("foo")

val foo2 = if (bar1) {
    "bar1"
} else if (bar2) {
    "bar2"
} else {
    "bar3"
}.plus("foo")"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2057 - Given an else with chained condition
    #[test]
    fn issue_2057_given_an_else_with_chained_condition() {
        let code = r#"val foo = if (System.currentTimeMillis() % 2 == 0L) {
    0
} else System.currentTimeMillis().toInt()"#;
        let formattedcode = r#"val foo = if (System.currentTimeMillis() % 2 == 0L) {
    0
} else {
    System.currentTimeMillis().toInt()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 8, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2057 - Given an if with chained condition
    #[test]
    fn issue_2057_given_an_if_with_chained_condition() {
        let code = r#"val foo = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toInt()
else {
    System.currentTimeMillis().toInt()
}"#;
        let formattedcode = r#"val foo = if (System.currentTimeMillis() % 2 == 0L) {
    System.currentTimeMillis().toInt()
} else {
    System.currentTimeMillis().toInt()
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 53, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 2420 - Given a single line else-if
    #[test]
    fn issue_2420_given_a_single_line_else_if() {
        let code = r#"fun foo() {
    if (foo) {
        doFoo()
    } else if (bar) doBar()
}"#;
        let formattedcode = r#"fun foo() {
    if (foo) {
        doFoo()
    } else if (bar) {
        doBar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 21, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 3088 - Given an if with an empty 'then' block then do not throw an exception
    #[test]
    fn issue_3088_given_an_if_with_an_empty_then_block_then_do_not_throw_an_exception() {
        let code = r#"fun foo() {
    if (false) else {
        false
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
