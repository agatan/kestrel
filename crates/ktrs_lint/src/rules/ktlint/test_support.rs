//! Test harness mirroring ktlint's `KtLintAssertThat` for the ported rule tests.
//!
//! Defaults follow ktlint's test setup rather than detekt's: code style `ktlint_official` and
//! no max line length (ktlint tests only enable `max_line_length` via `setMaxLineLength()` or
//! an editorconfig override). Rule config keys are the detekt wrapper keys (e.g.
//! `indentSize`, `maxLineLength`, `useTrailingCommaOnCallSite`).

#![allow(dead_code)]

use std::path::Path;

use crate::config::Config;
use crate::engine::{Engine, Issue};
use crate::rule::Edit;

/// `KtLintAssertThat.MAX_LINE_LENGTH_MARKER`.
pub const MAX_LINE_LENGTH_MARKER: &str = "Max line length marker:";
/// `KtLintAssertThat.EOL_CHAR`.
pub const EOL_CHAR: char = '#';

pub struct LintTest {
    rule_id: &'static str,
    code: String,
    code_style: String,
    props: Vec<(String, String)>,
    rule_set_props: Vec<(String, String)>,
    path: Option<String>,
    script: bool,
    /// Whether the test loads ktlint's `MaxLineLengthRule` (max line length then defaults to the
    /// code style's value instead of off).
    max_line_length_rule: bool,
    /// Rule properties whose ktlint default for `ktlint_official` differs from the wrapper default.
    official_defaults: Vec<(String, String)>,
}

/// Start a test for the rule with detekt id `rule_id` on `code`.
pub fn lint(rule_id: &'static str, code: &str) -> LintTest {
    LintTest {
        rule_id,
        code: code.to_owned(),
        code_style: "ktlint_official".to_owned(),
        props: Vec::new(),
        rule_set_props: Vec::new(),
        path: None,
        script: false,
        max_line_length_rule: false,
        official_defaults: Vec::new(),
    }
}

fn yaml_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

impl LintTest {
    /// Set a rule config property (detekt wrapper key).
    pub fn prop(mut self, key: &str, value: impl ToString) -> Self {
        self.props.retain(|(k, _)| k != key);
        self.props.push((key.to_owned(), value.to_string()));
        self
    }

    /// Set a rule set (`ktlint:`) config property, e.g. `indentStyle`.
    pub fn rule_set_prop(mut self, key: &str, value: impl ToString) -> Self {
        self.rule_set_props.retain(|(k, _)| k != key);
        self.rule_set_props.push((key.to_owned(), value.to_string()));
        self
    }

    /// `CODE_STYLE_PROPERTY` override (`ktlint_official`, `intellij_idea`, `android_studio`).
    pub fn code_style(mut self, style: &str) -> Self {
        self.code_style = style.to_owned();
        self
    }

    /// `MAX_LINE_LENGTH_PROPERTY` override.
    pub fn max_line_length(self, n: usize) -> Self {
        self.prop("maxLineLength", n)
    }

    /// `setMaxLineLength()`: the column of the first `EOL_CHAR` on the first line containing
    /// `MAX_LINE_LENGTH_MARKER` and ending with `EOL_CHAR`.
    pub fn set_max_line_length(self) -> Self {
        let n = self
            .code
            .split('\n')
            .find(|l| l.contains(MAX_LINE_LENGTH_MARKER) && l.ends_with(EOL_CHAR))
            .and_then(|l| l.find(EOL_CHAR).map(|i| l[..i].encode_utf16().count() + 1))
            .expect("missing max line length marker");
        self.max_line_length(n)
    }

    /// The ktlint test adds `MaxLineLengthRule`: without an explicit value the max line length is
    /// the code style default (ktlint_official 140, android_studio 100, intellij_idea off).
    pub fn with_max_line_length_rule(mut self) -> Self {
        self.max_line_length_rule = true;
        self
    }

    /// Use `value` for `key` when the code style is `ktlint_official` and the test does not set it
    /// (ktlint's `ktlintOfficialCodeStyleDefaultValue`).
    pub fn official_default(mut self, key: &str, value: impl ToString) -> Self {
        self.official_defaults.push((key.to_owned(), value.to_string()));
        self
    }

    /// `asKotlinScript()`.
    pub fn script(mut self) -> Self {
        self.script = true;
        self
    }

    /// `asFileWithPath(path)`.
    pub fn path(mut self, path: &str) -> Self {
        self.path = Some(path.to_owned());
        self
    }

    fn config(&self) -> Config {
        let mut y = String::from("ktlint:\n");
        y.push_str(&format!("  code_style: {}\n", yaml_quote(&self.code_style)));
        for (k, v) in &self.rule_set_props {
            y.push_str(&format!("  {k}: {}\n", yaml_quote(v)));
        }
        y.push_str(&format!("  {}:\n    active: true\n    autoCorrect: true\n", self.rule_id));
        let mut props = self.props.clone();
        if !props.iter().any(|(k, _)| k == "maxLineLength") {
            let v = match (self.max_line_length_rule, self.code_style.as_str()) {
                (true, "ktlint_official") => 140,
                (true, "android_studio") => 100,
                _ => i32::MAX as i64,
            };
            props.push(("maxLineLength".to_owned(), v.to_string()));
        }
        if self.code_style == "ktlint_official" {
            for (k, v) in &self.official_defaults {
                if !props.iter().any(|(pk, _)| pk == k) {
                    props.push((k.clone(), v.clone()));
                }
            }
        }
        for (k, v) in &props {
            y.push_str(&format!("    {k}: {}\n", yaml_quote(v)));
        }
        Config::from_yaml_str(&y).expect("test config")
    }

    fn file_path(&self) -> String {
        match &self.path {
            Some(p) => p.clone(),
            None if self.script => "File.kts".to_owned(),
            None => "File.kt".to_owned(),
        }
    }

    fn run(&self, autocorrect: bool) -> Vec<Issue> {
        let providers: Vec<_> = super::providers().into_iter().filter(|p| p.meta.id == self.rule_id).collect();
        assert_eq!(providers.len(), 1, "unknown rule {}", self.rule_id);
        let mut engine = Engine::new(&providers, &self.config(), Path::new("")).expect("engine");
        engine.autocorrect = autocorrect;
        let tree = if self.script { ktrs_syntax::parse_script(&self.code) } else { ktrs_syntax::parse_file(&self.code) };
        engine.lint(&self.file_path(), &tree)
    }

    /// Lint violations as `(line, col, message)` sorted by position.
    pub fn violations(&self) -> Vec<(u32, u32, String)> {
        let mut v: Vec<_> = self.run(false).into_iter().map(|i| (i.line, i.column, i.finding.message)).collect();
        v.sort();
        v
    }

    /// `hasLintViolations(...)` (order-insensitive, exact set).
    pub fn assert_violations(&self, expected: &[(u32, u32, &str)]) {
        let mut e: Vec<_> = expected.iter().map(|(l, c, m)| (*l, *c, (*m).to_owned())).collect();
        e.sort();
        assert_eq!(self.violations(), e, "\ncode:\n{}", self.code);
    }

    /// `hasNoLintViolations()`.
    pub fn assert_no_violations(&self) {
        assert_eq!(self.violations(), Vec::<(u32, u32, String)>::new(), "\ncode:\n{}", self.code);
    }

    /// The code after applying all autocorrect edits once (overlapping edits after the first are
    /// dropped).
    pub fn format(&self) -> String {
        let mut edits: Vec<Edit> = self.run(true).into_iter().flat_map(|i| i.finding.edits).collect();
        edits.sort_by_key(|e| (e.start, e.end));
        let mut out = String::with_capacity(self.code.len());
        let mut pos = 0u32;
        for e in edits {
            if e.start < pos {
                continue;
            }
            out.push_str(&self.code[pos as usize..e.start as usize]);
            out.push_str(&e.replacement);
            pos = e.end;
        }
        out.push_str(&self.code[pos as usize..]);
        out
    }

    /// `isFormattedAs(expected)`.
    pub fn assert_formatted(&self, expected: &str) {
        assert_eq!(self.format(), expected, "\ncode:\n{}", self.code);
    }

    /// Debug helper: the PSI-style tree dump of the code.
    pub fn dump(&self) -> String {
        let tree = if self.script { ktrs_syntax::parse_script(&self.code) } else { ktrs_syntax::parse_file(&self.code) };
        tree.debug_dump(&self.file_path())
    }
}
