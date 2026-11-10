//! Diagnostic messages: the default message patterns of `FirErrorsDefaultMessages` /
//! `FirJvmErrorsDefaultMessages` (generated [`super::message_table`]) and
//! `java.text.MessageFormat` formatting of rendered arguments.
//!
//! Port of the message part of compiler/frontend.common/src/org/jetbrains/kotlin/diagnostics/
//! rendering/{KtDiagnosticRenderers,AbstractKtDiagnosticWithParametersRenderer}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; arguments are rendered by
//! the checkers when the diagnostic is created (see [`super::renderers`]).

/// The default message pattern and parameter renderers of a factory; `None` for factories
/// that the released compiler does not register (newer upstream factories).
fn entry(factory: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    let all = super::message_table::MESSAGES;
    all.binary_search_by(|(n, _, _)| (*n).cmp(factory)).ok().map(|i| &all[i]).or_else(|| SYNTAX_MESSAGES.iter().find(|(n, _, _)| *n == factory))
}

/// `FirSyntaxErrorsDefaultMessages` (raw FIR building; not part of the generated table).
static SYNTAX_MESSAGES: [(&str, &str, &[&str]); 1] = [("SYNTAX", "Syntax error{0}.", &["OPTIONAL_COLON_TO_STRING"])];

/// The default message pattern of a factory.
pub fn pattern(factory: &str) -> Option<&'static str> {
    entry(factory).map(|e| e.1)
}

/// The names of the parameter renderers of a factory (`FirDiagnosticRenderers.SYMBOL` is
/// `"SYMBOL"`), in parameter order.
pub fn renderers(factory: &str) -> Option<&'static [&'static str]> {
    entry(factory).map(|e| e.2)
}

/// The rendered message of a diagnostic: `MessageFormat.format(pattern, renderedArguments)`, or
/// the pattern itself for factories without parameters (`SimpleKtDiagnosticRenderer`). `args`
/// are the arguments rendered by the checker that created the diagnostic.
pub fn render(factory: &str, args: &[String]) -> Option<String> {
    entry(factory).map(|(_, p, renderers)| if renderers.is_empty() { (*p).to_string() } else { format(p, args) })
}

/// The CLI text of a diagnostic: its message, or `FACTORY: args` for a factory without a
/// message in the released compiler.
pub fn render_or_raw(factory: &str, args: &[String]) -> String {
    match render(factory, args) {
        Some(m) => m,
        None if args.is_empty() => factory.to_owned(),
        None => format!("{factory}: {}", args.join(", ")),
    }
}

/// `MessageFormat.format(pattern, args)` for the syntax the default messages use: `{n}`
/// arguments, `{n,choice,...}` over an integer argument (with `{n,number,integer}` inside),
/// `''` for a quote and `'...'` quoted literal text.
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
                // The element up to its matching brace (choice formats nest braces).
                let mut element = String::new();
                let mut depth = 0;
                for d in chars.by_ref() {
                    match d {
                        '{' => depth += 1,
                        '}' if depth == 0 => break,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    element.push(d);
                }
                format_element(&element, args, pattern, &mut out);
            }
            _ => out.push(c),
        }
    }
    out
}

fn format_element(element: &str, args: &[String], pattern: &str, out: &mut String) {
    let mut parts = element.splitn(3, ',');
    let index = parts.next().unwrap_or("").trim();
    let Ok(n) = index.parse::<usize>() else { panic!("unsupported MessageFormat element {{{element}}} in {pattern:?}") };
    let Some(arg) = args.get(n) else {
        // `MessageFormat` keeps elements without an argument as they are.
        out.push('{');
        out.push_str(element);
        out.push('}');
        return;
    };
    match (parts.next().map(str::trim), parts.next()) {
        (None, _) => out.push_str(arg),
        (Some("number"), Some(style)) if style.trim() == "integer" => out.push_str(arg),
        (Some("choice"), Some(choices)) => {
            let Ok(value) = arg.parse::<f64>() else { panic!("choice argument {arg:?} of {pattern:?} is not a number") };
            out.push_str(&format(choose(choices, value, pattern), args));
        }
        _ => panic!("unsupported MessageFormat element {{{element}}} in {pattern:?}"),
    }
}

/// `ChoiceFormat.format`: the last choice whose limit is at most the value (`#`) or below it
/// (`<`), else the first one.
fn choose<'p>(choices: &'p str, value: f64, pattern: &str) -> &'p str {
    let mut chosen = None;
    for choice in choices.split('|') {
        let Some(at) = choice.find(['#', '<']) else { panic!("malformed choice {choice:?} in {pattern:?}") };
        let Ok(limit) = choice[..at].trim().parse::<f64>() else { panic!("malformed choice limit {choice:?} in {pattern:?}") };
        let applies = if choice.as_bytes()[at] == b'#' { value >= limit } else { value > limit };
        if applies || chosen.is_none() {
            chosen = Some(&choice[at + 1..]);
        }
        if !applies {
            break;
        }
    }
    chosen.unwrap_or("")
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
        let choice = "{0,choice,0#No type arguments|1#One type argument|1<{0,number,integer} type arguments} expected for ''{1}''.";
        assert_eq!(format(choice, &["0".into(), "A".into()]), "No type arguments expected for 'A'.");
        assert_eq!(format(choice, &["1".into(), "A".into()]), "One type argument expected for 'A'.");
        assert_eq!(format(choice, &["3".into(), "A".into()]), "3 type arguments expected for 'A'.");
    }
}
