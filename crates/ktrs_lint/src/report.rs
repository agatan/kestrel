//! Output formats.

use std::fmt::Write;

use crate::engine::{Issue, Severity};

/// Plain text, one issue per line: `path:line:column: message [RuleSet:RuleId]`.
pub fn text(issues: &[Issue]) -> String {
    let mut s = String::new();
    for i in issues {
        let suffix = if i.auto_corrected { " (auto-corrected)" } else { "" };
        let _ = writeln!(s, "{}:{}:{}: {} [{}:{}]{suffix}", i.path, i.line, i.column, i.finding.message, i.finding.rule_set, i.finding.rule);
    }
    s
}

fn xml_escape(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => r.push_str("&amp;"),
            '<' => r.push_str("&lt;"),
            '>' => r.push_str("&gt;"),
            '"' => r.push_str("&quot;"),
            '\'' => r.push_str("&apos;"),
            _ => r.push(c),
        }
    }
    r
}

/// Checkstyle XML as written by detekt's `CheckstyleOutputReport`.
pub fn checkstyle(issues: &[Issue]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<checkstyle version=\"4.3\">\n");
    let mut i = 0;
    while i < issues.len() {
        let path = &issues[i].path;
        let _ = writeln!(s, "<file name=\"{}\">", xml_escape(path));
        while i < issues.len() && &issues[i].path == path {
            let x = &issues[i];
            let sev = match x.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "info",
            };
            let _ = writeln!(
                s,
                "\t<error line=\"{}\" column=\"{}\" severity=\"{}\" message=\"{}\" source=\"detekt.{}\" />",
                x.line,
                x.column,
                sev,
                xml_escape(&x.finding.message),
                x.finding.rule
            );
            i += 1;
        }
        s.push_str("</file>\n");
    }
    s.push_str("</checkstyle>\n");
    s
}
