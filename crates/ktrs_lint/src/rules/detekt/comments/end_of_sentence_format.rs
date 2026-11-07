//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/EndOfSentenceFormat.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
//! Includes a port of `String.lastArgumentMatchesUrl` (detekt-psi-utils StringExtensions.kt).

use ktrs_syntax::kind::SyntaxKind::*;

use super::kdoc::{kt_is_whitespace, owner, KDoc};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

const MESSAGE: &str = "The first sentence of this KDoc does not end with the correct punctuation.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EndOfSentenceFormat",
            rule_set: "comments",
            description: "The first sentence in a KDoc comment should end with proper punctuation or with a correct URL.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(EndOfSentenceFormat {
                meta: meta.clone(),
                end_of_sentence_format: regex(meta, config, "endOfSentenceFormat", r"([.?!][ \t\n\r\f<])|([.?!:]$)"),
            })
        },
    }
}

struct EndOfSentenceFormat {
    meta: RuleMeta,
    end_of_sentence_format: JavaRegex,
}

impl Rule for EndOfSentenceFormat {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &doc in ctx.nodes(DOC_COMMENT) {
            if owner(t, doc).is_none() {
                continue;
            }
            let kdoc = KDoc::of(t, doc);
            let section = kdoc.default_section();
            let text = section.content();
            if text.is_empty() || starts_with_html_tag(&text) {
                continue;
            }
            if !self.contains_match_in(&text) && !last_argument_matches_url(&text) {
                let (start, end) = section.range();
                // The section's nearest KtElement is the KDoc's parent (declaration or modifier list).
                let element = t.parent(doc).unwrap_or(doc);
                ctx.report_range(element, start, end, MESSAGE);
            }
        }
    }
}

impl EndOfSentenceFormat {
    /// `Regex.containsMatchIn`. Java's `$` also matches before a final line terminator, which
    /// the Rust regex engine does not: try the text without that terminator as well.
    fn contains_match_in(&self, text: &str) -> bool {
        let r = &self.end_of_sentence_format;
        if r.contains_match_in(text) {
            return true;
        }
        let stripped = text
            .strip_suffix("\r\n")
            .or_else(|| text.strip_suffix(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']));
        stripped.is_some_and(|s| r.contains_match_in(s))
    }
}

/// `startsWith("<") && contains(Regex("^<.+>"))`: `.` does not match line terminators.
fn starts_with_html_tag(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('<') else { return false };
    let first_line = rest.split(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']).next().unwrap_or("");
    first_line.char_indices().skip(1).any(|(_, c)| c == '>')
}

/// detekt `String.lastArgumentMatchesUrl()`: the last whitespace-separated word is accepted by
/// `URL(word).toURI()`.
fn last_argument_matches_url(text: &str) -> bool {
    let trimmed = text.trim_end_matches(kt_is_whitespace);
    // `split(Regex("\\s+")).last()`; Java `\s` is `[ \t\n\x0B\f\r]`.
    let last = trimmed.rsplit([' ', '\t', '\n', '\x0b', '\x0c', '\r']).next().unwrap_or("");
    is_valid_url(last)
}

/// Approximates `java.net.URL(spec).toURI()` succeeding: a scheme with a JDK protocol handler,
/// a non-empty scheme-specific part, URI-legal characters and a numeric port.
fn is_valid_url(spec: &str) -> bool {
    let spec = spec.trim_matches(|c: char| c <= ' ');
    let Some(colon) = spec.find(':') else { return false };
    let scheme = &spec[..colon];
    let valid_scheme = scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !valid_scheme {
        return false;
    }
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "ftp" | "file" | "jar" | "mailto" | "jrt") {
        return false;
    }
    let rest = &spec[colon + 1..];
    if rest.is_empty() || scheme == "jar" && !rest.contains("!/") {
        return false;
    }
    let (body, fragment) = match rest.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (rest, None),
    };
    if body.is_empty() || fragment.is_some_and(|f| f.contains('#')) {
        return false;
    }
    let (authority, path) = match body.strip_prefix("//") {
        Some(after) => {
            let end = after.find(['/', '?']).unwrap_or(after.len());
            (Some(&after[..end]), &after[end..])
        }
        None => (None, body),
    };
    if let Some(authority) = authority {
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let port = match host_port.rfind(']') {
            Some(close) => host_port[close + 1..].strip_prefix(':'),
            None => host_port.split_once(':').map(|(_, p)| p),
        };
        if port.is_some_and(|p| !p.chars().all(|c| c.is_ascii_digit())) || !uri_chars_ok(authority, true) {
            return false;
        }
    }
    uri_chars_ok(path, false) && fragment.is_none_or(|f| uri_chars_ok(f, false))
}

/// Characters `java.net.URI` accepts: unreserved, reserved, `%XX` escapes and non-ASCII
/// "other" characters; brackets only in the authority (IPv6 literals).
fn uri_chars_ok(s: &str, authority: bool) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let ok = match c {
            b'%' => {
                let hex = |j: usize| b.get(j).is_some_and(u8::is_ascii_hexdigit);
                if !(hex(i + 1) && hex(i + 2)) {
                    return false;
                }
                i += 2;
                true
            }
            b'[' | b']' => authority,
            _ if c.is_ascii_alphanumeric() => true,
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' | b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+'
            | b'$' | b',' => true,
            _ => !c.is_ascii(),
        };
        if !ok {
            return false;
        }
        i += 1;
    }
    // Non-ASCII control and space characters are not "other" characters.
    s.chars().all(|c| c.is_ascii() || !(c.is_control() || c.is_whitespace()))
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/EndOfSentenceFormatSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_invalid_kdoc_endings_on_classes() {
        assert_eq!(count("\n/** Some doc */\nclass Test {\n}\n"), 1);
    }

    #[test]
    fn reports_invalid_kdoc_endings_on_function_with_expression_body() {
        let code = r#"
            /** Some doc */
            fun f(x: Int, y: Int, z: Int) =
                if (x == 0) y + z else x + y
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_invalid_kdoc_endings_on_properties() {
        let code = r#"
            class Test {
                /** Some doc */
                val test = 3
            }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_invalid_kdoc_endings_on_top_level_functions() {
        let code = r#"
            /** Some doc */
            fun test() = 3
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_invalid_kdoc_endings_on_functions() {
        let code = r#"
            class Test {
                /** Some doc */
                fun test() = 3
            }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_invalid_kdoc_endings() {
        let code = r#"
            class Test {
                /** Some doc-- */
                fun test() = 3
            }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_invalid_kdoc_endings_in_block() {
        let code = r#"
            /**
             * Something off abc@@
             */
            class Test {
            }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_validate_first_sentence_kdoc_endings_in_a_multi_sentence_comment() {
        let code = r#"
            /**
             * This sentence is correct.
             *
             * This sentence doesn't matter
             */
            class Test {
            }
            "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_kdoc_which_doesnt_contain_any_real_sentence() {
        let code = r#"
            /**
             */
            class Test {
            }
            "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_kdoc_which_doesnt_contain_any_real_sentence_but_many_tags() {
        let code = r#"
            /**
             * @configuration this - just an example (default: `150`)
             *
             * @active since v1.0.0
             */
            class Test {
            }
            "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_kdoc_which_doesnt_contain_any_real_sentence_but_html_tags() {
        let code = r#"
            /**
             *
             * <noncompliant>
             * fun foo(): Unit { }
             * </noncompliant>
             *
             * <compliant>
             * fun foo() { }
             * </compliant>
             *
             */
            class Test {
            }
            "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_invalid_kdoc_even_when_it_looks_like_it_contains_html_tags() {
        let code = r#"
            /**
             * < is the less-than sign --
             * ```
             * <code>this contains HTML, but doesn't start with a tag</code>
             * ```
             */
            class Test {
            }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_kdoc_ending_with_periods() {
        assert_eq!(count("\n/**\n * Something correct.\n */\nclass Test {\n}\n"), 0);
    }

    #[test]
    fn does_not_report_kdoc_ending_with_questionmarks() {
        assert_eq!(count("\n/**\n * Something correct?\n */\nclass Test {\n}\n"), 0);
    }

    #[test]
    fn does_not_report_kdoc_ending_with_exclamation_marks() {
        assert_eq!(count("\n/**\n * Something correct!\n */\nclass Test {\n}\n"), 0);
    }

    #[test]
    fn does_not_report_kdoc_ending_with_colon() {
        assert_eq!(count("\n/**\n * Something correct:\n */\nclass Test {\n}\n"), 0);
    }

    #[test]
    fn does_not_report_urls_in_comments() {
        let code = r#"
            /** http://www.google.com */
            class Test1 {
            }

            /** Look here
            http://google.com */
            class Test2 {
            }
            "#;
        assert_eq!(count(code), 0);
    }

    mod highlights_only_the_relevant_part_of_the_comment_5310 {
        use crate::rules::detekt::test_util::{lint, trim_indent};

        fn single_range(code: &str) -> ((u32, u32), (u32, u32)) {
            let code = trim_indent(code);
            let findings = lint(super::super::provider(), &code);
            assert_eq!(findings.len(), 1);
            let f = &findings[0];
            let lines = ktrs_syntax_lines(&code);
            ((f.line, f.column), lines(f.finding.end))
        }

        /// 1-based (line, column) of a byte offset in ASCII code.
        fn ktrs_syntax_lines(code: &str) -> impl Fn(u32) -> (u32, u32) + '_ {
            move |offset| {
                let before = &code[..offset as usize];
                let line = before.matches('\n').count() as u32 + 1;
                let col = (offset as usize - before.rfind('\n').map_or(0, |i| i + 1)) as u32 + 1;
                (line, col)
            }
        }

        #[test]
        fn function() {
            let code = r#"
                /**
                 * This sentence is correct invalid
                 *
                 * This sentence counts too, because it doesn't know where the other ends */
                fun test() = 3
                "#;
            assert_eq!(single_range(code), ((2, 2), (4, 75)));
        }

        #[test]
        fn property() {
            let code = r#"
                class Test {
                    /** This sentence is correct invalid
                        This sentence counts too, because it doesn't know where the other ends */
                    val test = 3
                }
                "#;
            assert_eq!(single_range(code), ((2, 8), (3, 80)));
        }

        #[test]
        fn class() {
            let code = r#"
                /**
                 * This sentence is correct invalid
                 *
                 * This sentence counts too, because it doesn't know where the other ends
                 */
                class Test
                "#;
            assert_eq!(single_range(code), ((2, 2), (4, 74)));
        }
    }

    #[test]
    fn url_validation() {
        use super::is_valid_url;
        assert!(is_valid_url("http://www.google.com"));
        assert!(is_valid_url("https://example.com:8080/a?b=c#d"));
        assert!(is_valid_url("mailto:a@b.c"));
        assert!(!is_valid_url("www.google.com"));
        assert!(!is_valid_url("http:"));
        assert!(!is_valid_url("foo:bar"));
        assert!(!is_valid_url("http://a.com/<x>"));
        assert!(!is_valid_url("http://a.com:abc/"));
    }
}
