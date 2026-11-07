//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoTrailingSpacesRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoTrailingSpaces.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoTrailingSpaces",
            rule_set: RULE_SET,
            description: "Detects trailing spaces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoTrailingSpaces { meta: meta.clone() }),
    }
}

struct NoTrailingSpaces {
    meta: RuleMeta,
}

impl Rule for NoTrailingSpaces {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(DOC_COMMENT) {
            check_kdoc(ctx, node);
        }
        for kind in [WHITE_SPACE, EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT] {
            for &node in ctx.nodes(kind) {
                let text = tree.node_text(node);
                if !text.contains(" \n") && !text.ends_with(' ') {
                    continue;
                }
                let has_next = tree.kt_next_leaf(node).is_some();
                let lines: Vec<&str> = text.split('\n').collect();
                let mut offset = tree.start(node);
                for (index, line) in lines.iter().enumerate() {
                    let keep = kind != EOL_COMMENT && index == lines.len() - 1 && has_next;
                    if !keep && line.ends_with(' ') {
                        let trimmed = line.trim_end();
                        let o = offset + trimmed.len() as u32;
                        emit_with_fix(ctx, node, o, "Trailing space(s)", || {
                            let fixed: Vec<&str> = lines
                                .iter()
                                .enumerate()
                                .map(|(i, l)| if kind != EOL_COMMENT && i == lines.len() - 1 && has_next { *l } else { l.trim_end() })
                                .collect();
                            vec![replace(tree, node, fixed.join("\n"))]
                        });
                    }
                    offset += line.len() as u32 + 1;
                }
            }
        }
    }
}

/// KDoc is a single token here. In PSI each maximal run of whitespace (spaces, tabs, line
/// breaks) inside a KDoc is one WHITE_SPACE leaf; ktlint reports the first trailing space before
/// a line break (regex ` +\n`) once per such leaf.
fn check_kdoc(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let text = tree.node_text(node);
    if !text.contains(" \n") {
        return;
    }
    let start = tree.start(node);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !matches!(bytes[i], b' ' | b'\t' | b'\n') {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n') {
            i += 1;
        }
        let run = &text[run_start..i];
        if let Some(pos) = run.find(" \n") {
            let first = run[..pos].trim_end_matches(' ').len();
            let o = start + (run_start + first) as u32;
            let (rs, re) = (start + run_start as u32, start + i as u32);
            emit_with_fix(ctx, node, o, "Trailing space(s)", || {
                vec![crate::rule::Edit { start: rs, end: re, replacement: TRAILING_SPACES.replace_all(run, "\n").into_owned() }]
            });
        }
    }
}

static TRAILING_SPACES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(" +\n").unwrap());

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoTrailingSpacesRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoTrailingSpaces";

/// Given some statements followed by a trailing space then do return lint errors
#[test]
fn given_some_statements_followed_by_a_trailing_space_then_do_return_lint_errors() {
    let code = r#"fun main() { 
    val a = 1 
 
     
} "#;
    let formattedcode = r#"fun main() {
    val a = 1


}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 13, "Trailing space(s)"),
        (2, 14, "Trailing space(s)"),
        (3, 1, "Trailing space(s)"),
        (4, 1, "Trailing space(s)"),
        (5, 2, "Trailing space(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some trailing spaces inside EOL comments then do return lint errors
#[test]
fn given_some_trailing_spaces_inside_eol_comments_then_do_return_lint_errors() {
    let code = r#"// 
// Some comment 
class Foo {
    //  
    // Some comment  
    fun bar() = "foobar"
}"#;
    let formattedcode = r#"//
// Some comment
class Foo {
    //
    // Some comment
    fun bar() = "foobar"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 3, "Trailing space(s)"),
        (2, 16, "Trailing space(s)"),
        (4, 7, "Trailing space(s)"),
        (5, 20, "Trailing space(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some trailing spaces inside block comments then do return lint errors
#[test]
fn given_some_trailing_spaces_inside_block_comments_then_do_return_lint_errors() {
    let code = r#"/* 
 * Some comment 
 */
class Foo {
    /*  
     * Some comment  
     */
    fun bar() = "foobar"
}"#;
    let formattedcode = r#"/*
 * Some comment
 */
class Foo {
    /*
     * Some comment
     */
    fun bar() = "foobar"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 3, "Trailing space(s)"),
        (2, 16, "Trailing space(s)"),
        (5, 7, "Trailing space(s)"),
        (6, 20, "Trailing space(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some trailing spaces inside KDoc then do return lint errors
#[test]
fn given_some_trailing_spaces_inside_kdoc_then_do_return_lint_errors() {
    let code = r#"/** 
 * Some comment 
 * 
 */
class Foo {
    /**  
     * Some comment  
     *  
     */
    fun bar() = "foobar"
}"#;
    let formattedcode = r#"/**
 * Some comment
 *
 */
class Foo {
    /**
     * Some comment
     *
     */
    fun bar() = "foobar"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 4, "Trailing space(s)"),
        (2, 16, "Trailing space(s)"),
        (3, 3, "Trailing space(s)"),
        (6, 8, "Trailing space(s)"),
        (7, 20, "Trailing space(s)"),
        (8, 7, "Trailing space(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1334 - trailing spaces should not delete indent of the next line
#[test]
fn issue_1334_trailing_spaces_should_not_delete_indent_of_the_next_line() {
    let code = r#"class Foo {
    // something
 
    /**
     * Some KDoc
     */
    val bar: String
 
    val foo = "foo"
}"#;
    let formattedcode = r#"class Foo {
    // something

    /**
     * Some KDoc
     */
    val bar: String

    val foo = "foo"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 1, "Trailing space(s)"),
        (8, 1, "Trailing space(s)"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1376 - trailing spaces should not delete blank line inside kdoc
#[test]
fn issue_1376_trailing_spaces_should_not_delete_blank_line_inside_kdoc() {
    let code = r#"/**
 Paragraph 1 which should be followed by a blank line.


 Paragraph 2 which should have a blank line before it.
 */
class MyClass"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1376 - trailing spaces should be removed from blank line inside kdoc
#[test]
fn issue_1376_trailing_spaces_should_be_removed_from_blank_line_inside_kdoc() {
    let code = r#"/**
 Paragraph 1 which should be followed by a blank line.
  
   
 Paragraph 2 which should have a blank line before it.
 */
class MyClass"#;
    let formattedcode = r#"/**
 Paragraph 1 which should be followed by a blank line.


 Paragraph 2 which should have a blank line before it.
 */
class MyClass"#;
    let t = lint(ID, code);
    t.assert_violations(&[(3, 1, "Trailing space(s)")]);
    t.assert_formatted(formattedcode);
}

}
