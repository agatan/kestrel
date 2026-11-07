//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/NoTabs.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util_part1::kt_element_or_parent;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const MESSAGE: &str = "Tab character is in use.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoTabs",
            rule_set: "style",
            description: "Checks if tabs are used in Kotlin files.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NoTabs { meta: meta.clone() }),
    }
}

struct NoTabs {
    meta: RuleMeta,
}

impl Rule for NoTabs {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        if !ctx.text().contains('\t') {
            return;
        }
        // `(!isPartOfString() || isStringInterpolated())`: whitespace tokens only occur in string
        // templates inside `${...}` entries, so every whitespace token qualifies.
        for &ws in ctx.nodes(WHITE_SPACE) {
            if t.node_text(ws).contains('\t') {
                let n = t.node(ws);
                ctx.report_range(kt_element_or_parent(t, ws), n.start, n.end, MESSAGE);
            }
        }
        // KDoc is a single token here; PSI has whitespace leaves inside it, which detekt visits.
        for &doc in ctx.nodes(DOC_COMMENT) {
            let text = t.node_text(doc);
            if !text.contains('\t') {
                continue;
            }
            let base = t.node(doc).start;
            let owner = kt_element_or_parent(t, doc);
            for (s, e) in kdoc_whitespace_tokens(text) {
                if text[s..e].contains('\t') {
                    ctx.report_range(owner, base + s as u32, base + e as u32, MESSAGE);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum KDocState {
    LineBeginning,
    ContentsBeginning,
    TagBeginning,
    TagTextBeginning,
    Contents,
}

/// Ranges of the `[ \t\f]+` runs the KDoc lexer (KDoc.flex) emits as `WHITE_SPACE`: at the
/// beginning of a line (before the leading asterisk) and after a tag name / tag subject.
/// Whitespace elsewhere is part of `KDOC_TEXT` / code block text. Code spans/blocks are not
/// tracked; their line-beginning whitespace is `WHITE_SPACE` as well.
fn kdoc_whitespace_tokens(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let is_ws = |c: u8| matches!(c, b' ' | b'\t' | 0x0c);
    let is_name = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'.' | b'`') || c >= 0x80;
    let mut out = Vec::new();
    let mut state = KDocState::ContentsBeginning;
    let mut i = if text.starts_with("/**") { 3 } else { 0 };
    while i < b.len() {
        let c = b[i];
        if c == b'\n' || c == b'\r' {
            state = KDocState::LineBeginning;
            i += 1;
            continue;
        }
        if is_ws(c) {
            let start = i;
            while i < b.len() && is_ws(b[i]) {
                i += 1;
            }
            if matches!(state, KDocState::LineBeginning | KDocState::TagBeginning | KDocState::TagTextBeginning) {
                out.push((start, i));
            }
            continue;
        }
        match state {
            KDocState::LineBeginning if c == b'*' => {
                while i < b.len() && b[i] == b'*' {
                    i += 1;
                }
                state = KDocState::ContentsBeginning;
            }
            KDocState::ContentsBeginning if c == b'@' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'_') => {
                let start = i + 1;
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let tag = &text[start..i];
                let reference_required =
                    ["throws", "exception", "param", "see", "property", "sample"].iter().any(|k| k.eq_ignore_ascii_case(tag));
                state = if reference_required { KDocState::TagBeginning } else { KDocState::TagTextBeginning };
            }
            KDocState::TagBeginning if is_name(c) || c == b'[' => {
                let close = if c == b'[' { b']' } else { 0 };
                while i < b.len() && !is_ws(b[i]) && b[i] != b'\n' && b[i] != b'\r' {
                    i += 1;
                    if close != 0 && b[i - 1] == close {
                        break;
                    }
                }
                state = KDocState::TagTextBeginning;
            }
            _ => {
                i += 1;
                state = KDocState::Contents;
            }
        }
    }
    out
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/NoTabsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn should_flag_a_line_that_contains_a_tab() {
        let code = trim_indent(
            "
            class NoTabsPositive {
            \tfun methodOk() { // reports 3
            \t\tprintln(\"A message\")

            \t}

              val str = \"${\t\tmethodOk()}\" // reports 1
              val multiStr = \"\"\"${\tmethodOk()}\"\"\" // reports 1
            }
            ",
        );
        assert_eq!(lint(super::provider(), &code).len(), 5);
    }

    #[test]
    fn should_not_flag_a_line_that_does_not_contain_a_tab() {
        let code = trim_indent(
            "
            class NoTabsNegative {

                fun methodOk() {
                    println(\"A message\")
                }

                val str = \"A \\t tab\t\"
                val multiStr = \"\"\"A \\t tab\t\"\"\"
            }
            ",
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_tabs_in_kdoc_leading_whitespace() {
        let code = "class A {\n\t/**\n\t * @param\tx\tfoo\tbar\n\t */\n\tfun f(x: Int) {}\n}\n";
        // `\t/**` + leading `\t ` of the two KDoc lines + `@param\tx\t` + the function's `\n\t`
        assert_eq!(lint(super::provider(), code).len(), 6);
    }
}
