//! Port of detekt-metrics/src/main/kotlin/dev/detekt/metrics/LinesOfCode.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::{NodeId, SyntaxTree};

/// `KtElement.linesOfCode()`: the number of distinct lines on which a token of `element` starts,
/// ignoring whitespace, comments and KDoc (detekt skips those subtrees; in our CST they are
/// single trivia tokens). Composite nodes, including empty ones, are not tokens.
pub fn lines_of_code(t: &SyntaxTree, element: NodeId) -> u32 {
    let text = t.text().as_bytes();
    let mut count = 0;
    let mut prev_start: Option<usize> = None;
    for id in std::iter::once(element).chain(t.descendants(element)) {
        let n = t.node(id);
        if !n.kind.is_token() || n.kind.is_trivia() {
            continue;
        }
        let start = n.start as usize;
        // Tokens are visited in text order, so a new line starts iff a line break lies between
        // the previous token start and this one (each byte is scanned at most once).
        if prev_start.is_none_or(|p| text[p..start].contains(&b'\n')) {
            count += 1;
        }
        prev_start = Some(start);
    }
    count
}

// detekt has no unit tests for `linesOfCode`; these pin down the behavior the LongMethod and
// LargeClass thresholds rely on.
#[cfg(test)]
mod tests {
    use ktrs_syntax::kind::SyntaxKind::*;
    use ktrs_syntax::NodeId;

    use super::lines_of_code;
    use crate::rules::detekt::test_util::trim_indent;

    fn loc_of_first(code: &str, kind: ktrs_syntax::SyntaxKind) -> u32 {
        let t = ktrs_syntax::parse_file(code);
        let id = t.descendants(NodeId::ROOT).find(|n| t.kind(*n) == kind).expect("node");
        lines_of_code(&t, id)
    }

    #[test]
    fn ignores_blank_lines_comments_and_kdoc() {
        let code = trim_indent(
            r#"
            /**
             * KDoc
             */
            fun f() {
                // comment

                /* block
                   comment */
                println() // trailing
            }
            "#,
        );
        assert_eq!(loc_of_first(&code, FUN), 3);
    }

    #[test]
    fn counts_each_line_once() {
        assert_eq!(loc_of_first("class A { fun f() = 1; val x = 2 }", CLASS), 1);
    }

    #[test]
    fn multiline_raw_string_counts_every_line() {
        // The lexer emits each raw string line (and each line break) as its own token.
        let code = "fun f() = \"\"\"\n  a\n  b\n\"\"\"";
        assert_eq!(loc_of_first(code, FUN), 4);
    }

    #[test]
    fn single_line_counts_one() {
        assert_eq!(loc_of_first("val x = 1", PROPERTY), 1);
    }
}
