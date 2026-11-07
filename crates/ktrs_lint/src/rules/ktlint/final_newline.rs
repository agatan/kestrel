//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FinalNewlineRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `insertFinalNewLine` property from detekt-rules-ktlint-wrapper
//! FinalNewline.kt (detekt contributors; Apache License 2.0).

use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, insert_at, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FinalNewline",
            rule_set: RULE_SET,
            description: "Detects missing final newlines",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(FinalNewline { meta: meta.clone(), insert_final_newline: config.bool_or("insertFinalNewLine", true) })
        },
    }
}

struct FinalNewline {
    meta: RuleMeta,
    /// `INSERT_FINAL_NEWLINE_PROPERTY`.
    insert_final_newline: bool,
}

impl Rule for FinalNewline {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let root = NodeId::ROOT;
        let len = tree.text_len(root);
        if len == 0 {
            return;
        }
        // `lastChildNodeOf(root)`: descends through `lastChildNode` (may end at an empty composite).
        let last = tree.last_leaf(root);
        if self.insert_final_newline {
            if !tree.is_white_space(last) || tree.is_white_space_without_newline(last) {
                emit_with_fix(ctx, root, last_char_start(ctx.text()), "File must end with a newline (\\n)", || vec![insert_at(len, "\n")]);
            }
        } else if tree.is_white_space_with_newline(last) {
            emit_with_fix(ctx, root, tree.start(last), "Redundant newline (\\n) at the end of file", || vec![remove(tree, last)]);
        }
    }
}

/// `textLength - 1`: the start of the last character (UTF-16 based in ktlint).
fn last_char_start(text: &str) -> u32 {
    text.char_indices().next_back().map_or(0, |(i, _)| i as u32)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FinalNewlineRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FinalNewline";

    #[test]
    fn required_empty_file() {
        lint(ID, "").prop("insertFinalNewLine", true).assert_no_violations();
    }

    #[test]
    fn required_missing() {
        let t = lint(ID, "fun name() {\n}").prop("insertFinalNewLine", true);
        t.assert_violations(&[(2, 1, "File must end with a newline (\\n)")]);
        t.assert_formatted("fun name() {\n}\n");
    }

    #[test]
    fn required_single_newline() {
        lint(ID, "fun name() {\n}\n").prop("insertFinalNewLine", true).assert_no_violations();
    }

    #[test]
    fn required_multiple_newlines() {
        lint(ID, "fun main() {\n}\n\n\n").prop("insertFinalNewLine", true).assert_no_violations();
    }

    #[test]
    fn not_required_empty_file() {
        lint(ID, "").prop("insertFinalNewLine", false).assert_no_violations();
    }

    #[test]
    fn not_required_missing() {
        lint(ID, "fun name() {\n}").prop("insertFinalNewLine", false).assert_no_violations();
    }

    #[test]
    fn not_required_present() {
        let t = lint(ID, "fun name() {\n}\n").prop("insertFinalNewLine", false);
        t.assert_violations(&[(2, 2, "Redundant newline (\\n) at the end of file")]);
        t.assert_formatted("fun name() {\n}");
    }
}

#[cfg(test)]
mod non_ascii_tests {
    use crate::rules::ktlint::test_support::lint;

    #[test]
    fn missing_newline_after_multibyte_char() {
        lint("FinalNewline", "val x = \"é\"\n// 日本").assert_violations(&[(2, 5, "File must end with a newline (\\n)")]);
    }
}
