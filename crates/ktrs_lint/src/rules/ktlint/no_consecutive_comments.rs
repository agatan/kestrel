//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoConsecutiveCommentsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoConsecutiveComments.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoConsecutiveComments",
            rule_set: RULE_SET,
            description: "Disallow consecutive comments in most cases.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NoConsecutiveComments { meta: meta.clone() }),
    }
}

struct NoConsecutiveComments {
    meta: RuleMeta,
}

impl Rule for NoConsecutiveComments {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // KDoc is a single DOC_COMMENT token: it plays the role of both KDOC_START and KDOC_END.
        for kind in [EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT] {
            for &node in ctx.nodes(kind) {
                let Some(prev) = tree.kt_prev_leaf_matching(node, |l| !tree.is_white_space(l) && tree.text_len(l) != 0) else { continue };
                let pk = tree.kind(prev);
                if !matches!(pk, EOL_COMMENT | BLOCK_COMMENT | DOC_COMMENT) {
                    continue;
                }
                let msg = if pk == DOC_COMMENT && kind == DOC_COMMENT {
                    format!("{} may not be preceded by {}", comment_type(kind), comment_type(pk))
                } else if pk == DOC_COMMENT {
                    format!(
                        "{} may not be preceded by {}. Reversed order is allowed though when separated by a newline.",
                        comment_type(kind),
                        comment_type(pk)
                    )
                } else if pk == BLOCK_COMMENT && kind == BLOCK_COMMENT {
                    format!("{} may not be preceded by {}", comment_type(kind), comment_type(pk))
                } else if pk == EOL_COMMENT && kind == EOL_COMMENT {
                    continue;
                } else if pk != kind
                    && tree.kt_prev_leaf(node).filter(|l| tree.is_white_space(*l)).map_or(0, |l| tree.node_text(l).matches('\n').count()) > 1
                {
                    continue;
                } else {
                    format!("{} may not be preceded by {} unless separated by a blank line", comment_type(kind), comment_type(pk))
                };
                emit(ctx, node, tree.start(node), msg);
            }
        }
    }
}

fn comment_type(kind: SyntaxKind) -> &'static str {
    match kind {
        EOL_COMMENT => "an EOL comment",
        BLOCK_COMMENT => "a block comment",
        _ => "a KDoc",
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoConsecutiveCommentsRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoConsecutiveComments";

/// Given a code style other than ktlint_official and some consecutive block comments then do no report a violation
#[test]
fn given_a_code_style_other_than_ktlint_official_and_some_consecutive_block_comments_then_do() {
    {
    // codeStyle = 'CODESTYLE:android_studio'
        let code = r#"// EOL comment
/* Block comment 1 */
/** KDoc 1 */
/* Block comment 2 */"#;
        let t = lint(ID, code).code_style("android_studio");
        // Deviation from ktlint: there the rule (Rule.OfficialCodeStyle) is skipped for other code
    // styles unless enabled explicitly; under detekt an active rule always runs (ktlint test
    // "... the rule has been enabled explicitly ...").
    t.assert_violations(&[
        (2, 1, "a block comment may not be preceded by an EOL comment unless separated by a blank line"),
        (3, 1, "a KDoc may not be preceded by a block comment unless separated by a blank line"),
        (4, 1, "a block comment may not be preceded by a KDoc. Reversed order is allowed though when separated by a newline."),
    ]);
    }
    {
    // codeStyle = 'CODESTYLE:intellij_idea'
        let code = r#"// EOL comment
/* Block comment 1 */
/** KDoc 1 */
/* Block comment 2 */"#;
        let t = lint(ID, code).code_style("intellij_idea");
        // Deviation from ktlint: there the rule (Rule.OfficialCodeStyle) is skipped for other code
    // styles unless enabled explicitly; under detekt an active rule always runs (ktlint test
    // "... the rule has been enabled explicitly ...").
    t.assert_violations(&[
        (2, 1, "a block comment may not be preceded by an EOL comment unless separated by a blank line"),
        (3, 1, "a KDoc may not be preceded by a block comment unless separated by a blank line"),
        (4, 1, "a block comment may not be preceded by a KDoc. Reversed order is allowed though when separated by a newline."),
    ]);
    }
}

/// Given some consecutive block comments then report a violation
#[test]
fn given_some_consecutive_block_comments_then_report_a_violation() {
    let code = r#"/* Block comment 1 */
/* Block comment 2 */

/* Block comment 3 */
/* Block comment 4 */ /* Block comment 5 */
/* Block comment 6 *//* Block comment 7 */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (2, 1, "a block comment may not be preceded by a block comment"),
        (4, 1, "a block comment may not be preceded by a block comment"),
        (5, 1, "a block comment may not be preceded by a block comment"),
        (5, 23, "a block comment may not be preceded by a block comment"),
        (6, 1, "a block comment may not be preceded by a block comment"),
        (6, 22, "a block comment may not be preceded by a block comment"),
    ]);
}

/// Given some consecutive KDocs then report a violation
#[test]
fn given_some_consecutive_kdocs_then_report_a_violation() {
    let code = r#"/** KDoc 1 */
/** KDoc 2 */

/** KDoc 3 */
/** KDoc 4 */ /** KDoc 5 */
/** KDoc 6 *//** KDoc 7 */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (2, 1, "a KDoc may not be preceded by a KDoc"),
        (4, 1, "a KDoc may not be preceded by a KDoc"),
        (5, 1, "a KDoc may not be preceded by a KDoc"),
        (5, 15, "a KDoc may not be preceded by a KDoc"),
        (6, 1, "a KDoc may not be preceded by a KDoc"),
        (6, 14, "a KDoc may not be preceded by a KDoc"),
    ]);
}

/// Given a KDoc and block comment > Given a KDoc followed by a block comment then report a violation
#[test]
fn given_a_kdoc_and_block_comment_given_a_kdoc_followed_by_a_block_comment_then_report_a_viol() {
    let code = r#"/** KDoc */
/* Block comment */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "a block comment may not be preceded by a KDoc. Reversed order is allowed though when separated by a newline.")]);
}

/// Given a KDoc and block comment > Given a block comment followed by a KDoc then report a violation
#[test]
fn given_a_kdoc_and_block_comment_given_a_block_comment_followed_by_a_kdoc_then_report_a_viol() {
    let code = r#"/* Block comment */
/** KDoc */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "a KDoc may not be preceded by a block comment unless separated by a blank line")]);
}

/// Given a KDoc and block comment > Given a block comment followed by a blank line and a KDoc then do not report a violation
#[test]
fn given_a_kdoc_and_block_comment_given_a_block_comment_followed_by_a_blank_line_and_a_kdoc_t() {
    let code = r#"/* Block comment */

/** KDoc */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a KDoc and EOL comment > Given a KDoc followed by an EOL comment then report a violation
#[test]
fn given_a_kdoc_and_eol_comment_given_a_kdoc_followed_by_an_eol_comment_then_report_a_violati() {
    let code = r#"/** KDoc */
// EOL comment"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "an EOL comment may not be preceded by a KDoc. Reversed order is allowed though when separated by a newline.")]);
}

/// Given a KDoc and EOL comment > Given an EOL comment followed by a KDoc then report a violation
#[test]
fn given_a_kdoc_and_eol_comment_given_an_eol_comment_followed_by_a_kdoc_then_report_a_violati() {
    let code = r#"// EOL comment
/** KDoc */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "a KDoc may not be preceded by an EOL comment unless separated by a blank line")]);
}

/// Given a KDoc and EOL comment > Given an EOL comment followed by a blank line and a KDoc then report a violation
#[test]
fn given_a_kdoc_and_eol_comment_given_an_eol_comment_followed_by_a_blank_line_and_a_kdoc_then() {
    let code = r#"// EOL comment

/** KDoc */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a block and EOL comment > Given an EOL comment followed by a block comment then report a violation
#[test]
fn given_a_block_and_eol_comment_given_an_eol_comment_followed_by_a_block_comment_then_report() {
    let code = r#"// EOL comment
/* Block comment */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "a block comment may not be preceded by an EOL comment unless separated by a blank line")]);
}

/// Given a block and EOL comment > Given an EOL comment followed by a blank line and a block comment then report a violation
#[test]
fn given_a_block_and_eol_comment_given_an_eol_comment_followed_by_a_blank_line_and_a_block_co() {
    let code = r#"// EOL comment

/* Block comment */"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a block and EOL comment > Given a block comment followed by an EOL comment then report a violation
#[test]
fn given_a_block_and_eol_comment_given_a_block_comment_followed_by_an_eol_comment_then_report() {
    let code = r#"/* Block comment */
// EOL comment"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "an EOL comment may not be preceded by a block comment unless separated by a blank line")]);
}

/// Given a block and EOL comment > Given a block comment followed by a blank line and an EOL comment then report a violation
#[test]
fn given_a_block_and_eol_comment_given_a_block_comment_followed_by_a_blank_line_and_an_eol_co() {
    let code = r#"/* Block comment */

// EOL comment"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given an EOL comment followed by another EOL comment then do not report a violation
#[test]
fn given_an_eol_comment_followed_by_another_eol_comment_then_do_not_report_a_violation() {
    let code = r#"// val foo = "foo"
// val bar = "bar""#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_no_violations();
}

}
