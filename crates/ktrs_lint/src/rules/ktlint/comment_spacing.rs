//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/CommentSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper CommentSpacing.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;

use super::common::{emit_with_fix, replace, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CommentSpacing",
            rule_set: RULE_SET,
            description: "Checks if comments have the right spacing",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(CommentSpacing { meta: meta.clone() }),
    }
}

struct CommentSpacing {
    meta: RuleMeta,
}

impl Rule for CommentSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(EOL_COMMENT) {
            // `!prevLeaf.isWhiteSpace20 && prevLeaf is LeafPsiElement` (false for a missing previous leaf).
            if tree.kt_prev_leaf(node).is_some_and(|p| !tree.is_white_space(p)) {
                emit_with_fix(ctx, node, tree.start(node), "Missing space before //", || {
                    vec![upsert_whitespace_before(tree, node, " ")]
                });
            }
            let text = tree.node_text(node);
            if utf16_len(text) != 2
                && !text.starts_with("// ")
                && !text.starts_with("//noinspection")
                && !text.starts_with("//region")
                && !text.starts_with("//endregion")
                && !text.starts_with("//language=")
            {
                emit_with_fix(ctx, node, tree.start(node), "Missing space after //", || {
                    let rest = text.strip_prefix("//").unwrap_or(text);
                    vec![replace(tree, node, format!("// {rest}"))]
                });
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/CommentSpacingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "CommentSpacing";

/// testLintValidCommentSpacing
#[test]
fn testlintvalidcommentspacing() {
    let code = r#"//
//noinspection AndroidLintRecycle
//region
//endregion
//language=SQL
// comment
var debugging = false // comment
var debugging = false // comment//word
    // comment"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// testFormatInvalidCommentSpacing
#[test]
fn testformatinvalidcommentspacing() {
    let code = r#"//comment
var debugging = false// comment
var debugging = false //comment
var debugging = false//comment
fun main() {
    System.out.println(//123
        "test"
    )
}
    //comment"#;
    let formattedcode = r#"// comment
var debugging = false // comment
var debugging = false // comment
var debugging = false // comment
fun main() {
    System.out.println( // 123
        "test"
    )
}
    // comment"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 1, "Missing space after //"),
        (2, 22, "Missing space before //"),
        (3, 23, "Missing space after //"),
        (4, 22, "Missing space before //"),
        (4, 22, "Missing space after //"),
        (6, 24, "Missing space before //"),
        (6, 24, "Missing space after //"),
        (10, 5, "Missing space after //"),
    ]);
    t.assert_formatted(formattedcode);
}

}
