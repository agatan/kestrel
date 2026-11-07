//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundCommaRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundComma.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, insert_at, remove, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundComma",
            rule_set: RULE_SET,
            description: "Reports spaces around commas",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundComma { meta: meta.clone() }),
    }
}

struct SpacingAroundComma {
    meta: RuleMeta,
}

impl Rule for SpacingAroundComma {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // `node is LeafPsiElement && node.textMatches(",")`: only COMMA tokens consist of a single
        // comma (KDoc is a single DOC_COMMENT token here, so KDoc text never matches).
        for &node in ctx.nodes(COMMA) {
            if tree.is_part_of_string(node) {
                continue;
            }
            if let Some(prev) = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space(*p)) {
                emit_with_fix(ctx, node, tree.start(prev), "Unexpected spacing before \",\"", || {
                    let is_preceded_by_comment = tree
                        .kt_prev_leaf_matching(prev, |l| !tree.is_white_space(l))
                        .is_some_and(|l| tree.is_part_of_comment(l));
                    match tree.kt_prev_code_leaf(node) {
                        // If comma is on new line and preceded by a comment, it should be moved
                        // before this comment (https://github.com/pinterest/ktlint/issues/367).
                        Some(previous_statement) if is_preceded_by_comment && tree.is_white_space_with_newline(prev) => {
                            let mut edits = vec![insert_at(tree.end(previous_statement), ","), remove(tree, node)];
                            if let Some(next) = tree.kt_next_leaf(node).filter(|n| tree.is_white_space(*n)) {
                                edits.push(remove(tree, next));
                            }
                            edits
                        }
                        _ => vec![remove(tree, prev)],
                    }
                });
            }
            if tree.kt_next_leaf(node).is_some_and(|n| !tree.is_white_space(n) && !matches!(tree.kind(n), RPAR | RBRACKET | GT)) {
                emit_with_fix(ctx, node, tree.start(node) + 1, "Missing spacing after \",\"", || {
                    vec![upsert_whitespace_after(tree, node, " ")]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundCommaRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundComma";

    /// Given some parameter list not having a parameter after the comma
    #[test]
    fn given_some_parameter_list_not_having_a_parameter_after_the_comma() {
        let code = r#"val foo1 = Foo(1,3)
val foo2 = Foo(1, 3)"#;
        let formattedcode = r#"val foo1 = Foo(1, 3)
val foo2 = Foo(1, 3)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 18, "Missing spacing after \",\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some string containing a comma not followed by a space
    #[test]
    fn given_some_string_containing_a_comma_not_followed_by_a_space() {
        let code = r#"val foo = "bar1,bar2""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some enumeration not having a space after each comma
    #[test]
    fn given_some_enumeration_not_having_a_space_after_each_comma() {
        let code = r#"enum class E {
    A, B,C
}"#;
        let formattedcode = r#"enum class E {
    A, B, C
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 10, "Missing spacing after \",\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some parameter list with an unexpected space before the comma
    #[test]
    fn given_some_parameter_list_with_an_unexpected_space_before_the_comma() {
        let code = r#"val foo = Foo(1 , 2)"#;
        let formattedcode = r#"val foo = Foo(1, 2)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 16, "Unexpected spacing before \",\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some parameter list with an unexpected newline before the comma
    #[test]
    fn given_some_parameter_list_with_an_unexpected_newline_before_the_comma() {
        let code = r#"fun fn(
    arg1: Int ,
    arg2: Int
    ,

    arg3: Int
) = Unit"#;
        let formattedcode = r#"fun fn(
    arg1: Int,
    arg2: Int,

    arg3: Int
) = Unit"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 14, "Unexpected spacing before \",\""),
            (3, 14, "Unexpected spacing before \",\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some parameter list with an EOL comment followed by comma on next line
    #[test]
    fn given_some_parameter_list_with_an_eol_comment_followed_by_comma_on_next_line() {
        let code = r#"fun fn(
    arg1: Int ,
    arg2: Int // some comment
    , arg3: Int
    // other comment
    , arg4: Int
) = Unit"#;
        let formattedcode = r#"fun fn(
    arg1: Int,
    arg2: Int, // some comment
    arg3: Int,
    // other comment
    arg4: Int
) = Unit"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 14, "Unexpected spacing before \",\""),
            (3, 30, "Unexpected spacing before \",\""),
            (5, 21, "Unexpected spacing before \",\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a parameter list with a space between a block comment and the comma
    #[test]
    fn given_a_parameter_list_with_a_space_between_a_block_comment_and_the_comma() {
        let code = r#"val foo1 = Foo(1 /* comment */ , 3)
val foo2 = Foo(1 /* comment */, 3)"#;
        let formattedcode = r#"val foo1 = Foo(1 /* comment */, 3)
val foo2 = Foo(1 /* comment */, 3)"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 31, "Unexpected spacing before \",\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an annotation parameter list with a trailing comma not followed by a space
    #[test]
    fn given_an_annotation_parameter_list_with_a_trailing_comma_not_followed_by_a_space() {
        let code = r#"@file:Suppress("unused", "UNUSED_PARAMETER", "UNUSED_VARIABLE",)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an annotation parameter array with a trailing comma not followed by a space
    #[test]
    fn given_an_annotation_parameter_array_with_a_trailing_comma_not_followed_by_a_space() {
        let code = r#"@file:Suppress(["unused", "UNUSED_PARAMETER", "UNUSED_VARIABLE",])"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a generic type parameter list with a trailing comma not followed by a space
    #[test]
    fn given_a_generic_type_parameter_list_with_a_trailing_comma_not_followed_by_a_space() {
        let code = r#"fun <T, R,> test() = Unit

fun foo() {
    test<Int, Double,>()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
