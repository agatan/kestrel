//! Diagnostic messages: the default message patterns of `FirErrorsDefaultMessages` /
//! `FirJvmErrorsDefaultMessages` (generated [`super::message_table`]) and
//! `java.text.MessageFormat` formatting of rendered arguments.
//!
//! Port of the message part of compiler/frontend.common/src/org/jetbrains/kotlin/diagnostics/
//! rendering/{KtDiagnosticRenderers,AbstractKtDiagnosticWithParametersRenderer}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; arguments are rendered by
//! the checkers when the diagnostic is created (see [`super::renderers`]).

/// The default message pattern of a factory; `None` for the few factories whose message is
/// built programmatically upstream (deprecation warnings with version suffixes).
pub fn pattern(factory: &str) -> Option<&'static str> {
    let all = super::message_table::MESSAGES;
    all.binary_search_by(|(n, _)| (*n).cmp(factory)).ok().map(|i| all[i].1)
}

/// The rendered message of a diagnostic.
pub fn render(factory: &str, args: &[String]) -> Option<String> {
    pattern(factory).map(|p| format(p, args))
}

/// `MessageFormat.format(pattern, args)` for the subset of the syntax the default messages use:
/// `{n}` arguments, `''` for a quote and `'...'` quoted literal text.
pub fn format(pattern: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    quoted = !quoted;
                }
            }
            '{' if !quoted => {
                let mut index = String::new();
                for d in chars.by_ref() {
                    if d == '}' {
                        break;
                    }
                    index.push(d);
                }
                // `{0,choice,...}` and other sub-formats are not used by the ported checkers.
                let n: usize = match index.split(',').next().and_then(|i| i.trim().parse().ok()) {
                    Some(n) => n,
                    None => panic!("unsupported MessageFormat element {{{index}}} in {pattern:?}"),
                };
                match args.get(n) {
                    Some(a) => out.push_str(a),
                    None => {
                        out.push('{');
                        out.push_str(&index);
                        out.push('}');
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_messages() {
        assert_eq!(render("USELESS_CAST", &[]).as_deref(), Some("Cast is redundant."));
        assert_eq!(
            render("RETURN_TYPE_MISMATCH", &["Int".into(), "String".into(), String::new(), String::new()]).as_deref(),
            Some("Return type mismatch: expected 'Int', actual 'String'.")
        );
        assert_eq!(format("'{0}' is ''{0}''", &["x".into()]), "{0} is 'x'");
        let all = super::super::message_table::MESSAGES;
        assert!(all.windows(2).all(|w| w[0].0 < w[1].0), "message table must be sorted");
    }
}
