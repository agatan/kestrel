//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoConsecutiveBlankLinesRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoConsecutiveBlankLines.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoConsecutiveBlankLines",
            rule_set: RULE_SET,
            description: "Reports consecutive blank lines",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoConsecutiveBlankLines { meta: meta.clone() }),
    }
}

struct NoConsecutiveBlankLines {
    meta: RuleMeta,
}

impl Rule for NoConsecutiveBlankLines {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(WHITE_SPACE) {
            // `node.prevSibling20 != null`
            if tree.parent(node).is_some_and(|p| tree.first_child(p) == Some(node)) {
                continue;
            }
            let text = tree.node_text(node);
            let newlines = text.bytes().filter(|b| *b == b'\n').count();
            if newlines < 2 {
                continue;
            }
            let eof = tree.kt_next_leaf(node).is_none();
            // `isBetweenClassAndPrimaryConstructor()`
            let between = tree.kt_prev_code_leaf(node).is_some_and(|p| {
                tree.kind(p) == IDENTIFIER
                    && tree.parent(p).is_some_and(|pp| tree.kind(pp) == CLASS)
                    && tree.next_sibling(node).is_some_and(|n| tree.kind(n) == PRIMARY_CONSTRUCTOR)
            });
            if newlines > 2 || eof || between {
                let mut split = text.split('\n');
                let first = split.next().unwrap_or("");
                let second = split.next().unwrap_or("");
                let offset = tree.start(node) + (first.len() + second.len()) as u32 + if between { 1 } else { 2 };
                emit_with_fix(ctx, node, offset, "Needless blank line(s)", || {
                    let last = text.rsplit('\n').next().unwrap_or("");
                    let mut s = String::from(first);
                    s.push('\n');
                    if !eof && !between {
                        s.push('\n');
                    }
                    s.push_str(last);
                    vec![replace(tree, node, s)]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoConsecutiveBlankLinesRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoConsecutiveBlankLines";

/// Given needless blank lines between declarations then do return lint errors
#[test]
fn given_needless_blank_lines_between_declarations_then_do_return_lint_errors() {
    let code = r#"package com.test


import com.test.util


val a = "a"


fun b() {
}


fun c()"#;
    let formattedcode = r#"package com.test

import com.test.util

val a = "a"

fun b() {
}

fun c()"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 1, "Needless blank line(s)"),
        (6, 1, "Needless blank line(s)"),
        (9, 1, "Needless blank line(s)"),
        (13, 1, "Needless blank line(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some blank lines at the end of the file > Given two blank lines at end of file then do return lint errors
#[test]
fn given_some_blank_lines_at_the_end_of_the_file_given_two_blank_lines_at_end_of_file_then_do() {
    let code = r#"fun main() {
}

"#;
    let formattedcode = r#"fun main() {
}
"#;
    let t = lint(ID, code);
    t.assert_violations(&[(4, 1, "Needless blank line(s)")]);
    t.assert_formatted(formattedcode);
}

/// Given some blank lines at the end of the file > Given three or more blank lines at end of file then do return lint errors
#[test]
fn given_some_blank_lines_at_the_end_of_the_file_given_three_or_more_blank_lines_at_end_of_fi() {
    let code = r#"fun main() {
}


"#;
    let formattedcode = r#"fun main() {
}
"#;
    let t = lint(ID, code);
    t.assert_violations(&[(4, 1, "Needless blank line(s)")]);
    t.assert_formatted(formattedcode);
}

/// Given a string with multiple blank lines then do no return lint errors
#[test]
fn given_a_string_with_multiple_blank_lines_then_do_no_return_lint_errors() {
    let code = r#"fun main() {
    println(
        """


        """
    )
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given some blank line between the class name and the primary constructor > Given one or more blank line between the class name and primary constructor then do return a lint error
#[test]
fn given_some_blank_line_between_the_class_name_and_the_primary_constructor_given_one_or_more() {
    let code = r#"class A

constructor(a: Int)

class B


private constructor(b: Int)"#;
    let formattedcode = r#"class A
constructor(a: Int)

class B
private constructor(b: Int)"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 1, "Needless blank line(s)"),
        (6, 1, "Needless blank line(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some blank line between the class name and the primary constructor > Given a class followed bij an EOL comment and a blank line before the constructor then do no return a lint error
#[test]
fn given_some_blank_line_between_the_class_name_and_the_primary_constructor_given_a_class_fol() {
    let code = r#"class A // comment

constructor(a: Int)"#;
    let formattedcode = r#"class A // comment
constructor(a: Int)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "Needless blank line(s)")]);
    t.assert_formatted(formattedcode);
}

/// should not raise NPE on linting Kotlin script file
#[test]
fn should_not_raise_npe_on_linting_kotlin_script_file() {
    let code = r#"import java.net.URI

plugins {
    `java-library`
}"#;
    let t = lint(ID, code).script();
    t.assert_no_violations();
}

/// Given single blank line in dot qualified expression should not return lint errors
#[test]
fn given_single_blank_line_in_dot_qualified_expression_should_not_return_lint_errors() {
    let code = r#"fun foo(inputText: String) {
    inputText

        .lowercase(Locale.getDefault())
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given multiple blank line in dot qualified expression should return lint error
#[test]
fn given_multiple_blank_line_in_dot_qualified_expression_should_return_lint_error() {
    let code = r#"fun foo(inputText: String) {
    inputText


        .lowercase(Locale.getDefault())
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 1, "Needless blank line(s)"),
    ]);
    t.assert_formatted(r#"fun foo(inputText: String) {
    inputText

        .lowercase(Locale.getDefault())
}"#);
}

/// Issue 1987 - Class without body but followed by multiple blank lines until end of file should not throw exception
#[test]
fn issue_1987_class_without_body_but_followed_by_multiple_blank_lines_until_end_of_file_shoul() {
    let code = r#"class Foo


"#;
    let formattedcode = r#"class Foo
"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 1, "Needless blank line(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

}
