//! Shared plumbing for the ktlint wrapper rules: settings as passed by detekt's
//! `KtlintRule` (code style, indent config, max line length), the `emit` translation and a
//! before/after traversal.
//!
//! Partly derived from detekt-rules-ktlint-wrapper (KtlintRule.kt, ConfigProperty.kt;
//! Copyright detekt contributors; Apache License 2.0) and
//! ktlint-rule-engine-core/src/main/kotlin/com/pinterest/ktlint/rule/engine/core/api/IndentConfig.kt and
//! ASTNodeExtension.kt from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko;
//! MIT License). Modified: translated to Rust.
//!
//! The wrapper does not read `.editorconfig` files: every ktlint editorconfig property a rule
//! uses is either set from the detekt rule config (`overrideEditorConfigProperties`) or takes
//! ktlint's default for the configured code style. ktlint's own suppression mechanisms
//! (`ktlint-disable`, `@Suppress("ktlint:...")`) are rule-engine features and do not apply under
//! the wrapper; only detekt's `@Suppress` handling (engine) does.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{Edit, FileContext};

pub const RULE_SET: &str = "ktlint";

/// ktlint `CodeStyleValue`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeStyle {
    AndroidStudio,
    IntellijIdea,
    KtlintOfficial,
}

impl CodeStyle {
    /// Parsing of `ktlint_code_style` (`SafeEnumValueParser` on a lower-cased value; an invalid
    /// value falls back to the property default `ktlint_official`).
    pub fn parse(s: &str) -> CodeStyle {
        match s.to_ascii_lowercase().as_str() {
            "android_studio" => CodeStyle::AndroidStudio,
            "intellij_idea" => CodeStyle::IntellijIdea,
            _ => CodeStyle::KtlintOfficial,
        }
    }
}

/// Value of a wrapper setting looked up on the rule config first, then on the rule set config
/// (`KtlintRule.codeStyle` / `indentStyle`).
fn rule_or_rule_set_str(config: &Config, key: &str, default: &str) -> String {
    if config.has(key) {
        return config.str_or(key, default);
    }
    match config.parent() {
        Some(p) => p.str_or(key, default),
        None => default.to_owned(),
    }
}

/// `KtlintRule.codeStyle` (default `intellij_idea`).
pub fn code_style(config: &Config) -> CodeStyle {
    CodeStyle::parse(&rule_or_rule_set_str(config, "code_style", "intellij_idea"))
}

/// `configWithAndroidVariants`: whether the *rule set* `code_style` is `android_studio`.
pub fn is_android(config: &Config) -> bool {
    config.parent().is_some_and(|p| p.str_or("code_style", "") == "android_studio")
}

/// `configWithAndroidVariants(default, androidDefault)` for an Int property.
pub fn int_with_android_variant(config: &Config, key: &str, default: i64, android_default: i64) -> i64 {
    config.int_or(key, if is_android(config) { android_default } else { default })
}

/// `configWithAndroidVariants(default, androidDefault)` for a Boolean property.
pub fn bool_with_android_variant(config: &Config, key: &str, default: bool, android_default: bool) -> bool {
    config.bool_or(key, if is_android(config) { android_default } else { default })
}

/// `MAX_LINE_LENGTH_PROPERTY_OFF`.
pub const MAX_LINE_LENGTH_OFF: usize = i32::MAX as usize;

/// `EditorConfig.maxLineLength()` with the value the wrapper passes (`maxLineLength`,
/// default 120 or 100 for `android_studio`; the wrapper always marks the max-line-length rule
/// as enabled). Non-positive values mean "off".
pub fn max_line_length(config: &Config) -> usize {
    let v = int_with_android_variant(config, "maxLineLength", 120, 100);
    if v <= 0 || v >= i32::MAX as i64 {
        MAX_LINE_LENGTH_OFF
    } else {
        v as usize
    }
}

/// `INDENT_SIZE_PROPERTY` from the wrapper's `indentSize` (default 4, non-positive -> 4).
pub fn indent_size(config: &Config) -> usize {
    let v = config.int_or("indentSize", 4);
    if v <= 0 {
        4
    } else {
        v as usize
    }
}

/// `IndentConfig.IndentStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentStyle {
    Space,
    Tab,
}

/// Port of ktlint `IndentConfig`.
#[derive(Clone, Debug)]
pub struct IndentConfig {
    pub style: IndentStyle,
    /// Number of spaces equivalent to one tab.
    pub tab_width: usize,
    indent: String,
}

impl IndentConfig {
    pub fn new(style: IndentStyle, tab_width: usize) -> IndentConfig {
        let indent = match style {
            IndentStyle::Tab => "\t".to_owned(),
            IndentStyle::Space => " ".repeat(tab_width),
        };
        IndentConfig { style, tab_width, indent }
    }

    /// From the wrapper settings `indentStyle` (rule, then rule set; default `space`) and
    /// `indentSize`.
    pub fn from_config(config: &Config) -> IndentConfig {
        let style = match rule_or_rule_set_str(config, "indentStyle", "space").to_ascii_lowercase().as_str() {
            "tab" => IndentStyle::Tab,
            _ => IndentStyle::Space,
        };
        IndentConfig::new(style, indent_size(config))
    }

    /// One indent level (`indent`).
    #[inline]
    pub fn indent(&self) -> &str {
        &self.indent
    }

    /// `childIndentOf(node)`: `"\n"` + node indent + one level.
    pub fn child_indent_of(&self, tree: &SyntaxTree, node: NodeId) -> String {
        let mut s = tree.kt_indent(node);
        s.push_str(&self.indent);
        s
    }

    /// `siblingIndentOf(node)`.
    pub fn sibling_indent_of(&self, tree: &SyntaxTree, node: NodeId) -> String {
        let mut s = self.parent_indent_of(tree, node);
        s.push_str(&self.indent);
        s
    }

    /// `parentIndentOf(node)`.
    pub fn parent_indent_of(&self, tree: &SyntaxTree, node: NodeId) -> String {
        tree.kt_indent(tree.parent(node).expect("parentIndentOf on root"))
    }

    fn after_last_newline(text: &str) -> &str {
        match text.rfind('\n') {
            Some(i) => &text[i + 1..],
            None => text,
        }
    }

    /// `toNormalizedIndent(text)`.
    pub fn to_normalized_indent(&self, text: &str) -> String {
        let indent = Self::after_last_newline(text);
        match self.style {
            IndentStyle::Space => indent.replace('\t', &" ".repeat(self.tab_width)),
            IndentStyle::Tab => "\t".repeat(self.indent_level_from(indent)),
        }
    }

    /// `indentLevelFrom(text)`.
    pub fn indent_level_from(&self, text: &str) -> usize {
        let indent = Self::after_last_newline(text);
        let spaces: usize = indent.chars().map(|c| if c == '\t' { self.tab_width } else { 1 }).sum();
        spaces / self.tab_width
    }

    fn unexpected_indent_char(&self) -> char {
        match self.style {
            IndentStyle::Tab => ' ',
            IndentStyle::Space => '\t',
        }
    }

    /// `containsUnexpectedIndentChar(text)`.
    pub fn contains_unexpected_indent_char(&self, text: &str) -> bool {
        text.contains(self.unexpected_indent_char())
    }

    /// `indexOfFirstUnexpectedIndentChar(text)` (byte index).
    pub fn index_of_first_unexpected_indent_char(&self, text: &str) -> Option<usize> {
        text.find(self.unexpected_indent_char())
    }

    /// `unexpectedIndentCharDescription`.
    pub fn unexpected_indent_char_description(&self) -> &'static str {
        match self.style {
            IndentStyle::Space => "tab",
            IndentStyle::Tab => "space",
        }
    }
}

/// detekt `KtlintRule.emitFinding` for a ktlint `emit(offset, message, canBeAutoCorrected)`
/// made while visiting `node`: the finding's entity is `node`, its location is `offset`
/// (`TextLocation(offset, offset + 1)`).
pub fn emit(ctx: &mut FileContext<'_>, node: NodeId, offset: u32, message: impl Into<String>) {
    let offset = floor_char_boundary(ctx.text(), offset);
    let end = char_end(ctx.text(), offset);
    ctx.report_range(node, offset, end, message);
}

/// [`emit`] with an autocorrection; `fix` is only evaluated when autocorrect is enabled.
pub fn emit_with_fix(
    ctx: &mut FileContext<'_>,
    node: NodeId,
    offset: u32,
    message: impl Into<String>,
    fix: impl FnOnce() -> Vec<Edit>,
) {
    let offset = floor_char_boundary(ctx.text(), offset);
    let end = char_end(ctx.text(), offset);
    let edits = if ctx.autocorrect { fix() } else { Vec::new() };
    ctx.report_with_fix(node, offset, end, message, edits);
}

/// ktlint offsets are UTF-16 based; a port computing an offset inside a multi-byte character
/// (e.g. `textLength - 1`) is mapped to the start of that character instead of panicking later.
fn floor_char_boundary(text: &str, offset: u32) -> u32 {
    let mut o = (offset as usize).min(text.len());
    while !text.is_char_boundary(o) {
        o -= 1;
    }
    o as u32
}

/// End of the character starting at `offset` (clamped to the text).
fn char_end(text: &str, offset: u32) -> u32 {
    let o = offset as usize;
    match text.get(o..).and_then(|r| r.chars().next()) {
        Some(c) => (o + c.len_utf8()) as u32,
        None => offset.min(text.len() as u32),
    }
}

/// Replace the text of `node`.
pub fn replace(tree: &SyntaxTree, node: NodeId, text: impl Into<String>) -> Edit {
    let n = tree.node(node);
    Edit { start: n.start, end: n.end, replacement: text.into() }
}

/// Remove `node`.
pub fn remove(tree: &SyntaxTree, node: NodeId) -> Edit {
    replace(tree, node, "")
}

/// Insert `text` at `offset`.
pub fn insert_at(offset: u32, text: impl Into<String>) -> Edit {
    Edit { start: offset, end: offset, replacement: text.into() }
}

/// `upsertWhitespaceBeforeMe(text)` as a text edit: replaces the whitespace leaf directly
/// before `node` (or `node` itself if it is whitespace), else inserts before `node`.
pub fn upsert_whitespace_before(tree: &SyntaxTree, node: NodeId, text: impl Into<String>) -> Edit {
    if tree.kind(node) == WHITE_SPACE {
        return replace(tree, node, text);
    }
    match tree.kt_prev_leaf(node) {
        Some(p) if tree.kind(p) == WHITE_SPACE => replace(tree, p, text),
        _ => insert_at(tree.start(node), text),
    }
}

/// `upsertWhitespaceAfterMe(text)` as a text edit.
pub fn upsert_whitespace_after(tree: &SyntaxTree, node: NodeId, text: impl Into<String>) -> Edit {
    if tree.kind(node) == WHITE_SPACE {
        return replace(tree, node, text);
    }
    let after = tree.next_leaf(tree.last_leaf(node));
    let after = after.and_then(|a| if tree.text_len(a) == 0 { tree.kt_next_leaf(a) } else { Some(a) });
    match after {
        Some(n) if tree.kind(n) == WHITE_SPACE => replace(tree, n, text),
        _ => insert_at(tree.end(node), text),
    }
}

/// Phase of a [`walk`] visit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visit {
    /// `beforeVisitChildNodes`.
    Enter,
    /// `afterVisitChildNodes`.
    Exit,
}

/// Depth-first traversal of all nodes (root included) calling `f(node, Enter)` before and
/// `f(node, Exit)` after the children, like ktlint's rule visitor. Use this only for rules whose
/// logic depends on visiting order; prefer `ctx.nodes(kind)` otherwise.
pub fn walk(tree: &SyntaxTree, mut f: impl FnMut(NodeId, Visit)) {
    let mut stack: Vec<NodeId> = Vec::with_capacity(64);
    for i in 0..tree.len() as u32 {
        while let Some(&top) = stack.last() {
            if tree.node(top).subtree_end <= i {
                stack.pop();
                f(top, Visit::Exit);
            } else {
                break;
            }
        }
        let id = NodeId(i);
        f(id, Visit::Enter);
        stack.push(id);
    }
    while let Some(top) = stack.pop() {
        f(top, Visit::Exit);
    }
}
