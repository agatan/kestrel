//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoMultipleSpacesRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoMultipleSpaces.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoMultipleSpaces",
            rule_set: RULE_SET,
            description: "Reports multiple space usages",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoMultipleSpaces { meta: meta.clone() }),
    }
}

struct NoMultipleSpaces {
    meta: RuleMeta,
}

impl Rule for NoMultipleSpaces {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(WHITE_SPACE) {
            let text = tree.node_text(node);
            // `removeIndentation()`: the part before the first line break.
            let before = text.split('\n').next().unwrap_or("");
            if before.len() > 1 {
                emit_with_fix(ctx, node, tree.start(node) + 1, "Unnecessary long whitespace", || {
                    vec![replace(tree, node, format!(" {}", &text[before.len()..]))]
                });
            }
        }
        // KDoc is a single DOC_COMMENT token in ktrs. Whitespace leaves inside a KDoc are only
        // separate PSI nodes around tags and leading asterisks; multiple spaces between a KDoc
        // tag name and its subject (`@param  foo`) are such a leaf (the alignment exception only
        // applies after the markdown link, i.e. before the description).
        for &node in ctx.nodes(DOC_COMMENT) {
            let text = tree.node_text(node);
            if !text.contains("  ") {
                continue;
            }
            let mut line_start = 0;
            for line in text.split('\n') {
                let trimmed = line.trim_start_matches([' ', '\t']).trim_start_matches('*').trim_start_matches([' ', '\t']);
                if let Some(rest) = trimmed.strip_prefix('@') {
                    let name_len = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
                    let after = &rest[name_len..];
                    let spaces = after.len() - after.trim_start_matches(' ').len();
                    if spaces > 1 && !after.trim_start().is_empty() {
                        let ws = line_start + (line.len() - trimmed.len()) + 1 + name_len;
                        let o = tree.start(node) + ws as u32;
                        emit_with_fix(ctx, node, o + 1, "Unnecessary long whitespace", || {
                            vec![crate::rule::Edit { start: o, end: o + spaces as u32, replacement: " ".to_owned() }]
                        });
                    }
                }
                line_start += line.len() + 1;
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoMultipleSpacesRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoMultipleSpaces";

/// Given a whitespace element not being an indent containing multiple spaces then replace it with a single space
#[test]
fn given_a_whitespace_element_not_being_an_indent_containing_multiple_spaces_then_replace_it() {
    let code = r#"fun main() {
    x(1,  3)
}"#;
    let formattedcode = r#"fun main() {
    x(1, 3)
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 10, "Unnecessary long whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a whitespace element containing multiple tabs then replace it with a single space
#[test]
fn given_a_whitespace_element_containing_multiple_tabs_then_replace_it_with_a_single_space() {
    let code = r#"fun main() {
    x(1,		3)
    val fooBar = "Foo		Bar"
}"#;
    let formattedcode = r#"fun main() {
    x(1, 3)
    val fooBar = "Foo		Bar"
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 10, "Unnecessary long whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given KDoc with multiple consecutive spaces in kdoc then do not return lint errors
#[test]
fn given_kdoc_with_multiple_consecutive_spaces_in_kdoc_then_do_not_return_lint_errors() {
    let code = r#"/**
 * Gets Blabla from user.
 *
 * @param blabls12      1234
 * @param blabla123     6789
 * @param blabla        5678
 * @param longparam345  4567890
 * @param userId        567890
 * @return the user profile
 *
 */"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// test multiple spaces in the beginning of the file
#[test]
fn test_multiple_spaces_in_the_beginning_of_the_file() {
    let code = r#"  package my.company.android"#;
    let formattedcode = r#" package my.company.android"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 2, "Unnecessary long whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a line having one or more trailing spaces followed by an indented line should not remove the newline and indentation
#[test]
fn given_a_line_having_one_or_more_trailing_spaces_followed_by_an_indented_line_should_not_re() {
    let code = r#"class Foo1 { 
    fun foo1() = 42
}
class Foo2 {  
    fun foo2() = 42
}"#;
    let formattedcode = r#"class Foo1 { 
    fun foo1() = 42
}
class Foo2 { 
    fun foo2() = 42
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(4, 14, "Unnecessary long whitespace")]);
    t.assert_formatted(formattedcode);
}

}
