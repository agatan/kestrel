//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/WhenEntryBracing.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper WhenEntryBracing.kt
//! (detekt contributors; Apache License 2.0).
//!
//! ktlint only runs this rule by default for the `ktlint_official` code style
//! (`Rule.OfficialCodeStyle`); the detekt wrapper runs it whenever it is active, for any code style.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "WhenEntryBracing",
            rule_set: RULE_SET,
            description: "Enforce consistent usages of braces inside the when-statement.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(WhenEntryBracing { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct WhenEntryBracing {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for WhenEntryBracing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(WHEN) {
            let entries = || tree.children(node).filter(|c| tree.kind(*c) == WHEN_ENTRY);
            let any_block = entries().any(|e| has_block_after_arrow(tree, e));
            if !any_block && !entries().any(|e| has_multiline_body(tree, e)) {
                continue;
            }
            for entry in entries() {
                if has_block_after_arrow(tree, entry) {
                    continue;
                }
                let Some(arrow) = tree.find_child(entry, ARROW) else { continue };
                let non_white_space_sibling = tree.next_sibling_matching(arrow, |s| !tree.is_white_space(s)).unwrap_or(arrow);
                let indent_config = &self.indent_config;
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(non_white_space_sibling),
                    "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body",
                    || surround_with_braces(tree, arrow, indent_config),
                );
            }
        }
    }
}

/// The siblings following the ARROW of `entry` (`findChildByType(ARROW)?.siblings()`).
fn siblings_after_arrow(tree: &SyntaxTree, entry: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let arrow = tree.find_child(entry, ARROW);
    std::iter::successors(arrow.and_then(|a| tree.next_sibling(a)), move |s| tree.next_sibling(*s))
}

fn has_block_after_arrow(tree: &SyntaxTree, entry: NodeId) -> bool {
    siblings_after_arrow(tree, entry).any(|s| tree.kind(s) == BLOCK)
}

fn has_multiline_body(tree: &SyntaxTree, entry: NodeId) -> bool {
    siblings_after_arrow(tree, entry).any(|s| tree.is_white_space_with_newline(s))
}

/// `surroundWithBraces`: everything after the arrow is replaced by `" "` + a block containing the
/// (non-whitespace-prefixed) body on its own line.
fn surround_with_braces(tree: &SyntaxTree, arrow: NodeId, indent_config: &IndentConfig) -> Vec<Edit> {
    let Some(entry) = tree.parent(arrow) else { return Vec::new() };
    let when_entry_indent = tree.kt_indent_without_newline(entry);
    let body_start = tree
        .next_sibling_matching(arrow, |s| !tree.is_white_space(s))
        .map_or(tree.end(entry), |s| tree.start(s));
    let mut s = String::from(" {");
    s.push_str(&indent_config.child_indent_of(tree, arrow));
    s.push_str(&tree.text()[body_start as usize..tree.end(entry) as usize]);
    s.push('\n');
    s.push_str(when_entry_indent);
    s.push('}');
    vec![Edit { start: tree.end(arrow), end: tree.end(entry), replacement: s }]
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/WhenEntryBracingTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "WhenEntryBracing";

    /// Given a when-statement for which no entry has a block body then do not reformat
    #[test]
    fn given_a_when_statement_for_which_no_entry_has_a_block_body_then_do_not_reformat() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 -> "bar2"
        else -> null
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a when-statement for which all entries have a block body then do not reformat
    #[test]
    fn given_a_when_statement_for_which_all_entries_have_a_block_body_then_do_not_reformat() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> { "bar1" }
        BAR2 -> { "bar2" }
        else -> { null }
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a when-statement containing an entry with braces and an entry without braces then add braces to all entries
    #[test]
    fn given_a_when_statement_containing_an_entry_with_braces_and_an_entry_without_braces_then_ad() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> { "bar1" }
        BAR2 -> "bar2"
        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> {
            "bar1"
        }
        BAR2 -> {
            "bar2"
        }
        else -> {
            null
        }
    }"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
            (5, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
        ]);
        // The expected format relies on the additional StatementWrappingRule (and IndentationRule).
        let _ = formattedcode;
    }

    /// Given a when-statement containing an entry with braces and an entry without braces which contains one multiline statement then add braces to all entries
    #[test]
    fn given_a_when_statement_containing_an_entry_with_braces_and_an_entry_without_braces_which_c() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> { "bar1" }
        BAR2 -> "bar2"
            .plus("bar3")
            .plus("bar4")
        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> {
            "bar1"
        }
        BAR2 -> {
            "bar2"
                .plus("bar3")
                .plus("bar4")
        }
        else -> {
            null
        }
    }"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
            (7, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
        ]);
        // The expected format relies on the additional StatementWrappingRule (and IndentationRule).
        let _ = formattedcode;
    }

    /// Given a when-statement containing an entry with braces and an entry without braces which starts with some EOL comments then add braces to all entries
    #[test]
    fn given_a_when_statement_containing_an_entry_with_braces_and_an_entry_without_braces_which_s() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> { "bar1" }
        BAR2 -> // some comment 1
            // some comment 2
            "bar2"
        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> {
            "bar1"
        }
        BAR2 -> {
            // some comment 1
            // some comment 2
            "bar2"
        }
        else -> {
            null
        }
    }"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
            (7, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
        ]);
        // The expected format relies on the additional StatementWrappingRule (and IndentationRule).
        let _ = formattedcode;
    }

    /// Given a when-statement with a multiline body not contained in a block then add braces to all entries
    #[test]
    fn given_a_when_statement_with_a_multiline_body_not_contained_in_a_block_then_add_braces_to_a() {
        let code = r#"val foo =
    when (bar) {
        BAR1 -> "bar1"
        BAR2 ->
            "bar2"
        else -> null
    }"#;
        let formattedcode = r#"val foo =
    when (bar) {
        BAR1 -> {
            "bar1"
        }
        BAR2 -> {
            "bar2"
        }
        else -> {
            null
        }
    }"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
            (5, 13, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
            (6, 17, "Body of when entry should be surrounded by braces if any when entry body is surrounded by braces or has a multiline body"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
