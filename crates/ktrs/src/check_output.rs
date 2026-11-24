//! What `ktrs check` writes to stdout: the type-check diagnostics and the lint issues as text,
//! as checkstyle XML (lint only) or as one JSON document for tools and coding agents. Progress,
//! warnings and errors of ktrs itself always go to stderr.

use std::path::Path;

use serde::Serialize;

use crate::cache::ReportedDiagnostic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Checkstyle,
    Json,
}

impl Format {
    pub fn parse(name: &str) -> Option<Format> {
        match name {
            "text" => Some(Format::Text),
            "checkstyle" => Some(Format::Checkstyle),
            "json" => Some(Format::Json),
            _ => None,
        }
    }
}

/// The JSON document (`--format json`). Field names are the contract of the format; add fields,
/// do not rename or remove them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    /// The ktrs version that wrote the document.
    version: &'static str,
    /// The process exit code: 0 passed, 1 diagnostics or lint failures, 2 ktrs could not check
    /// (the reason is on stderr; the lists below are then what was found until then).
    exit_code: u8,
    summary: Summary,
    /// kotlinc-compatible diagnostics, sorted by file and position.
    diagnostics: Vec<Diagnostic>,
    /// detekt/ktlint findings, sorted by file and position.
    lint: Vec<LintIssue>,
    /// Files whose analysis crashed (a ktrs failure, never a pass).
    internal_errors: Vec<String>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Summary {
    /// Diagnostics that fail the compilation, plus internal errors.
    errors: usize,
    warnings: usize,
    lint_issues: usize,
    lint_errors: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Diagnostic {
    source: &'static str,
    file: String,
    line: u32,
    column: u32,
    /// `error` or `warning`, as kotlinc reports it.
    severity: &'static str,
    /// kotlinc's diagnostic factory name, e.g. `TYPE_MISMATCH`.
    factory: String,
    message: String,
    /// Whether the diagnostic fails the compilation (`-Werror` makes warnings fail).
    fails_compilation: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LintIssue {
    source: &'static str,
    file: String,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
    severity: &'static str,
    rule: String,
    rule_set: String,
    message: String,
    auto_corrected: bool,
}

impl LintIssue {
    /// By file and position, then by what tells two findings at one position apart.
    fn sort_key(&self) -> (&Path, u32, u32, u32, u32, &str, &str, &str) {
        (Path::new(&self.file), self.line, self.column, self.end_line, self.end_column, &self.rule_set, &self.rule, &self.message)
    }
}

/// Collects (JSON) or prints (text, checkstyle) what the check reports.
pub struct Output {
    format: Format,
    doc: Document,
}

impl Output {
    pub fn new(format: Format) -> Output {
        Output {
            format,
            doc: Document { version: env!("CARGO_PKG_VERSION"), exit_code: 0, summary: Summary::default(), diagnostics: Vec::new(), lint: Vec::new(), internal_errors: Vec::new() },
        }
    }

    /// A type-check diagnostic, in report order.
    pub fn type_diagnostic(&mut self, d: &ReportedDiagnostic) {
        if self.format != Format::Json {
            println!("{}", d.line);
            return;
        }
        if d.fails {
            self.doc.summary.errors += 1;
        }
        if !d.error {
            self.doc.summary.warnings += 1;
        }
        self.doc.diagnostics.push(Diagnostic {
            source: "kotlinc",
            file: d.path.to_string_lossy().into_owned(),
            line: d.position.0,
            column: d.position.1,
            severity: if d.error { "error" } else { "warning" },
            factory: d.factory.clone(),
            message: d.message.clone(),
            fails_compilation: d.fails,
        });
    }

    /// A file whose type check crashed (the rendered line).
    pub fn internal_error(&mut self, line: &str) {
        if self.format != Format::Json {
            println!("{line}");
            return;
        }
        self.doc.summary.errors += 1;
        self.doc.internal_errors.push(line.to_owned());
    }

    /// The lint issues of the run (after baselines), in report order.
    pub fn lint(&mut self, issues: &[ktrs_lint::Issue]) {
        match self.format {
            Format::Text => print!("{}", ktrs_lint::report::text(issues)),
            Format::Checkstyle => print!("{}", ktrs_lint::report::checkstyle(issues)),
            Format::Json => {
                for i in issues {
                    let severity = match i.severity {
                        ktrs_lint::Severity::Error => "error",
                        ktrs_lint::Severity::Warning => "warning",
                        ktrs_lint::Severity::Info => "info",
                    };
                    if i.severity == ktrs_lint::Severity::Error && !i.auto_corrected {
                        self.doc.summary.lint_errors += 1;
                    }
                    self.doc.lint.push(LintIssue {
                        source: "detekt",
                        file: i.path.clone(),
                        line: i.line,
                        column: i.column,
                        end_line: i.end_line,
                        end_column: i.end_column,
                        severity,
                        rule: i.finding.rule.to_string(),
                        rule_set: i.finding.rule_set.to_string(),
                        message: i.finding.message.clone(),
                        auto_corrected: i.auto_corrected,
                    });
                }
                self.doc.summary.lint_issues += issues.len();
            }
        }
    }

    /// Writes the JSON document (nothing in the other formats).
    pub fn finish(mut self, exit_code: u8) {
        if self.format != Format::Json {
            return;
        }
        // detekt task groups are linted one after another: order the whole list like
        // `diagnostics`.
        self.doc.lint.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        self.doc.exit_code = exit_code;
        match serde_json::to_string_pretty(&self.doc) {
            Ok(text) => println!("{text}"),
            Err(e) => eprintln!("error: the JSON report could not be written: {e}"),
        }
    }
}
