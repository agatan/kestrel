//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/MaxLineLength.kt
//! and of the line helpers of detekt-psi-utils/src/main/kotlin/dev/detekt/psi/StringExtensions.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part1::{kotlin_lines, kt_elements_in_parents, text_offset, utf16_len};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;

const DESCRIPTION: &str = "Line detected, which is longer than the defined maximum line length in the code style.";

/// Java's `\s` (ASCII only).
const WS: &str = r"[ \t\n\x0B\f\r]";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MaxLineLength",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            // detekt `lastArgumentMatchesMarkdownUrlSyntax`
            let url_non_capturing = r"(?:(?!\s).)+";
            let title_with_braces = r"\([^\(\\\n]*(?:\\.[^\)\\\n]*)*\)";
            let title_with_quotes = r#"(["'])(?:(?!(?:\1|\\)).)*(?:\\.(?:(?!(?:\1|\\)).)*)*\1"#;
            let title = format!("(?:{title_with_quotes}|{title_with_braces})");
            let markdown = format!(r"\[.+\]\({url_non_capturing}(?:\s+{title})?\s*\)[.,]?$").replace(r"\s", WS);
            Box::new(MaxLineLength {
                meta: meta.clone(),
                max_line_length: config.int_or("maxLineLength", 120).max(0) as usize,
                exclude_package_statements: config.bool_or("excludePackageStatements", true),
                exclude_import_statements: config.bool_or("excludeImportStatements", true),
                exclude_comment_statements: config.bool_or("excludeCommentStatements", false),
                exclude_raw_strings: config.bool_or("excludeRawStrings", true),
                markdown_url: JavaRegex::new(&markdown).expect("valid markdown url regex"),
                kotlin_reference_url: JavaRegex::new(r"\[[A-Za-z0-9_|.]*\][.,]?$").expect("valid reference regex"),
            })
        },
    }
}

struct MaxLineLength {
    meta: RuleMeta,
    max_line_length: usize,
    exclude_package_statements: bool,
    exclude_import_statements: bool,
    exclude_comment_statements: bool,
    exclude_raw_strings: bool,
    markdown_url: JavaRegex,
    kotlin_reference_url: JavaRegex,
}

impl Rule for MaxLineLength {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for (offset, line) in kotlin_lines(ctx.text()) {
            if line.len() <= self.max_line_length || self.is_valid_line(t, offset, line) {
                continue;
            }
            let len = line.len() as u32;
            // findFirstMeaningfulKtElementInParents(...) ?: file
            let element = kt_elements_in_parents(t, offset, len)
                .into_iter()
                .find(|e| !t.node_text(*e).chars().all(|c| c.is_whitespace() || c == '"'))
                .unwrap_or(NodeId::ROOT);
            ctx.report_range(element, offset, offset + len, DESCRIPTION);
        }
    }
}

impl MaxLineLength {
    fn is_valid_line(&self, t: &SyntaxTree, offset: u32, line: &str) -> bool {
        utf16_len(line) <= self.max_line_length
            || self.is_ignored_statement(t, offset, line)
            || last_argument_matches_url(line)
            || self.markdown_url.contains_match_in(line.trim_end())
            || self.kotlin_reference_url.contains_match_in(line.trim_end())
    }

    fn is_ignored_statement(&self, t: &SyntaxTree, offset: u32, line: &str) -> bool {
        let trimmed = line.trim_start();
        (self.exclude_package_statements && trimmed.starts_with("package "))
            || (self.exclude_import_statements && trimmed.starts_with("import "))
            || (self.exclude_comment_statements && (trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*')))
            || (self.exclude_raw_strings && contains_raw_string(t, offset, line))
    }
}

/// `findKtElementInParents(...).sortedBy { it.textOffset }.lastOrNull()?.isInsideRawString()`
/// (which actually checks for any string template).
fn contains_raw_string(t: &SyntaxTree, offset: u32, line: &str) -> bool {
    let mut elements = kt_elements_in_parents(t, offset, line.len() as u32);
    elements.sort_by_key(|e| text_offset(t, *e)); // stable, like Kotlin's sortedBy
    elements.last().is_some_and(|e| t.kind(*e) == STRING_TEMPLATE || t.ancestor_of_kind(*e, STRING_TEMPLATE).is_some())
}

/// detekt `String.lastArgumentMatchesUrl()`: the last whitespace separated word is accepted by
/// `URL(it).toURI()`.
fn last_argument_matches_url(line: &str) -> bool {
    let trimmed = line.trim_end();
    let last = trimmed.rsplit([' ', '\t', '\n', '\x0B', '\x0C', '\r']).next().unwrap_or("");
    is_java_url(last)
}

/// Approximates `java.net.URL(spec).toURI()` succeeding: a protocol with a JDK handler and a
/// scheme-specific part made of legal URI characters.
fn is_java_url(spec: &str) -> bool {
    let Some(colon) = spec.find(':') else { return false };
    let protocol = spec[..colon].to_ascii_lowercase();
    if !matches!(protocol.as_str(), "http" | "https" | "ftp" | "file" | "jar" | "mailto" | "jrt") {
        return false;
    }
    let rest = &spec[colon + 1..];
    if rest.is_empty() || rest == "//" || (protocol == "jar" && !rest.contains("!/")) {
        return false;
    }
    let authority_end = if let Some(a) = rest.strip_prefix("//") { 2 + a.find(['/', '?', '#']).unwrap_or(a.len()) } else { 0 };
    let bytes = rest.as_bytes();
    let mut seen_fragment = false;
    let mut i = 0;
    for (idx, c) in rest.char_indices() {
        if idx < i {
            continue;
        }
        i = idx + c.len_utf8();
        match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' => {}
            '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')' | ';' | '/' | '?' | ':' | '@' | '&' | '=' | '+' | '$' | ',' => {}
            '[' | ']' if idx < authority_end => {}
            '#' if !seen_fragment => seen_fragment = true,
            '%' => {
                let hex = |k: usize| bytes.get(k).is_some_and(|b| b.is_ascii_hexdigit());
                if !(hex(idx + 1) && hex(idx + 2)) {
                    return false;
                }
                i = idx + 3;
            }
            c if !c.is_ascii() && !c.is_control() && !c.is_whitespace() => {}
            _ => return false,
        }
    }
    true
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/MaxLineLengthSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, starts, text_location_of, text_locations, trim_indent};

    fn some_long_lines() -> String {
        trim_indent(
            r#"
            class MaxLineLength {
                companion object {
                    val LOREM_IPSUM = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."

                    val A_VERY_LONG_MULTI_LINE = """
                        This is another very very very very very very very very, very long multiline String that will break the MaxLineLength"
                    """.trimIndent()
                }

                val loremIpsumField = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."

                val longMultiLineField = """
                        This is another very very very very very very very very
                        very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very
                        very long multiline String that will break the MaxLineLength
                    """.trimIndent()

                val longMultiLineFieldWithLineBreaks =
                    """
                        This is another very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very
                        very long multiline String with Line Break that will break the MaxLineLength
                    """.trimIndent()

                val longMultiLineFieldWithLeadingQuote =
                    """
                        "This is yet another very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very"
                        "very long multiline String with Line Break that will break the MaxLineLength"
                    """.trimIndent()

                fun main() {
                    val thisIsAVeryLongValName = "This is a very, very long String that will break the MaxLineLength"

                    if (thisIsAVeryLongValName.length > "This is not quite as long of a String".length) {
                        println("It's indeed a very long String")
                    }

                    val hello = anIncrediblyLongAndComplexMethodNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot()
                    val loremIpsum = getLoremIpsum()

                    println(hello)
                    println(loremIpsum)

                }

                // https://longurlmaker.com/go?id=z4Is.gd8c11rangy50farawayRedirx1drawn%2Bout60c3protractedTinyLinkstringylingeringfar%2BreachinglMyURLSHurl86018lengthy7frunningoutstretched1111ilengthy2xSimURLSmallr800xSimURL361juEasyURLSimURL0022faraway1095xhighfar%2Boff1618sustained0Shima8961toutstretchedexpanded0stretch611220drawn%2BoutdwkTightURL8kDoioplongish10Xil14b101ShredURLTraceURLbptoweringB6512TinyURL6towering0rGetShorty004bm5301URLprotracted0prolonged61MooURLy1948jspread%2Bout428u0t3stretchingfarawaylasting11ShredURLc2bDigBigexpandedX.se90a20TinyURL26WapURLr1cprolongedkelongatedc1f2c01loftylengthycontinuede7WapURLgGetShorty2NutshellURLcontinued6a2lastingr5protracted1expandeddistantspread%2BoutURl.iersustainedNotLongSHurl3w2SimURL011xSnipURL02GetShorty2prolonged0f02f60blingeringIs.gd301URLTinyLinktowering3d200t01osustained2WapURL90ShortURL11spread%2Boute02URLPieFly2toweringDwarfurl70elongated9s070SnipURL6Is.gd7spread%2Boutc0hy210vtcnf43Redirxb9148n1lingering6PiURL16URLcutaspread%2BoutYATUCoutstretchede70lUlimita1e610ShortenURL1lnk.inenduringUlimit0U760l8m72011793v7020TightURLelongatedYATUCt6UrlTeaetc91e5kspun%2Bout010d1e1b1Dwarfurl6Shortlinksb0sustained0enlarged6great1187e5e690URLCutter1spun%2Bout10drawn%2Bouttall4EasyURLDecentURLenduringd1eTraceURL5yGetShortyTinyLinkfar%2Boff1prolonged4cc0stretcheddeepprotracted3f001elongate9018ystretchinglastingi7TinyURL7expanded910continuedremotef8sustainedz175lingeringcbloftyprolonged10079running0UlimitB6515Shrinkr00LiteURL1loftyoutstretchedclnk.in3farawayg5runningTinyLinkspread%2Bout1stringy11c036greatfarawaystretchingefar%2Boff31spread%2Bout4kDoiopMooURL53m19Beam.tolastingShredURL1s25ShimBeam.to8nstretchtowering80StartURLShortURL4lengthened018Is.gdNotLongzWapURLNutshellURLe2spun%2Bout119elongated7elongated5outstretchedh8k1stringyloftyShredURL84running06308d071Minilien3wg3UrlTealoftystretchedwCanURLfar%2Boff7atf104083towering820ganglingw35m1a063LiteURLt081NanoRef361lnk.in0deep0Shrinkr6e80far%2Boff9170Redirxy6btspread%2Boutsustained10UlimitShortlinks2toweringGetShorty3ShrinkrDecentURLsustaineddbg1nfShortURL331a001enlargedB65RedirxelongatedMinilien809UrlT
                fun anIncrediblyLongAndComplexMethodNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot(): String {
                    return "Hello"
                }

                fun getLoremIpsum() = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."
            }
            "#,
        )
    }

    #[test]
    fn should_report_no_errors_when_max_line_length_is_set_to_200() {
        assert!(lint_with(super::provider(), "maxLineLength: 200", &some_long_lines()).is_empty());
    }

    #[test]
    fn should_report_all_errors_with_default_max_line_length() {
        assert_eq!(lint(super::provider(), &some_long_lines()).len(), 3);
    }

    #[test]
    fn should_report_all_errors_with_default_max_line_length_including_raw_strings() {
        assert_eq!(lint_with(super::provider(), "excludeRawStrings: false", &some_long_lines()).len(), 7);
    }

    #[test]
    fn should_report_meaningful_signature_for_all_violations() {
        // detekt checks the entity signature; the closest equivalent is that each finding is
        // attached to a declaration-level element rather than the file.
        let findings = lint(super::provider(), &some_long_lines());
        assert_eq!(findings.len(), 3);
        assert!(findings.iter().all(|f| f.finding.element != ktrs_syntax::NodeId::ROOT));
    }

    #[test]
    fn should_not_report_raw_string_with_spaces_7555() {
        let code = trim_indent(
            r#"
            class MaxLineLength {
                val longSingleLineRawString1 =
                    """This is first yet another very very very very very very very very very very very very very very very very very very very very very very very very very very very very"""

                val longSingleLineRawString2 =
                    """
                        This is second yet another very very very very very very very very very very very very very very very very very very very very very very very very very very very very"""

                val longSingleLineRawString3 =

                    """
                        This is third yet another very very very very very very very very very very very very very very very very very very very very very very very very very very very"""

                val longSingleLineRawString4 =

                    """

                        This is third yet another very very very very very very very very very very very very very very very very very very very very very very very very very very very"""

                val longSingleLineRawString2WithTrimIndent =
                    """
                        This is second yet another very very very very very very very very very very very very very very very very very very very very very very very very very very very very"""
                    .trimIndent()
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_report_as_lines_are_suppressed() {
        let code = trim_indent(
            r#"
            class MaxLineLengthSuppressed {
                companion object {
                    @Suppress("MaxLineLength")
                    val LOREM_IPSUM = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."

                    @Suppress("MaxLineLength")
                    val A_VERY_LONG_MULTI_LINE = """
                        This is anotehr very very very very very very very very, very long multiline String that will break the MaxLineLength"
                    """.trimIndent()
                }

                @Suppress("MaxLineLength")
                val loremIpsumField = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."

                @Suppress("MaxLineLength")
                val longMultiLineField = """
                        This is anotehr very very very very very very very very
                        very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very
                        very long multiline String that will break the MaxLineLength
                    """.trimIndent()

                @Suppress("MaxLineLength")
                val longMultiLineFieldWithLineBreaks =
                    """
                        This is anotehr very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very very
                        very long multiline String with Line Break that will break the MaxLineLength
                    """.trimIndent()

                fun main() {
                    val thisIsAVeryLongValName = "This is a very, very long String that will break the MaxLineLength"

                    if (thisIsAVeryLongValName.length > "This is not quite as long of a String".length) {
                        println("It's indeed a very long String")
                    }

                    @Suppress("MaxLineLength")
                    val hello = anIncrediblyLongAndComplexMethodNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot()
                    val loremIpsum = getLoremIpsum()

                    println(hello)
                    println(loremIpsum)

                }

                fun anIncrediblyLongAndComplexMethodNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot(): String {
                    return "Hello"
                }

                @Suppress("MaxLineLength")
                fun getLoremIpsum() = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."
            }

            @Suppress("MaxLineLength")
            class AClassWithSuperLongNameItIsSooooLongThatIHaveTroubleThinkingAboutAVeryLongNameManThisIsReallyHardToFillAllTheNecessaryCharacters

            @Suppress("MaxLineLength")
            class AClassWithReallyLongCommentsInside {
                /*
                 a really long line that is inside a normal comment ------------------------------------------------------------------------------------------------>
                 */

                /**
                 a really long line that is inside a KDoc comment   ------------------------------------------------------------------------------------------------>
                 */
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    fn long_package_and_imports() -> String {
        trim_indent(
            r#"
            package anIncrediblyLongAndComplexPackageNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot

            import java.nio.file.attribute.PosixFileAttributeView
            "#,
        )
    }

    #[test]
    fn should_not_report_the_package_statement_and_import_statements_by_default() {
        assert!(lint_with(super::provider(), "maxLineLength: 40", &long_package_and_imports()).is_empty());
    }

    #[test]
    fn should_report_the_package_statement_and_import_statements_if_theyre_enabled() {
        let cfg = "maxLineLength: 40\nexcludePackageStatements: false\nexcludeImportStatements: false";
        assert_eq!(lint_with(super::provider(), cfg, &long_package_and_imports()).len(), 2);
    }

    #[test]
    fn should_not_report_anything_if_both_package_and_import_statements_are_disabled() {
        let cfg = "maxLineLength: 40\nexcludePackageStatements: true\nexcludeImportStatements: true";
        assert!(lint_with(super::provider(), cfg, &long_package_and_imports()).is_empty());
    }

    fn long_comments() -> String {
        trim_indent(
            r#"
            class MaxLineLengthWithLongComments {
                // Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua.
                /* Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua. */

                /*
                 * Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua.
                 */
                companion object {
                    val LOREM_IPSUM = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."
                }

                val loremIpsumField = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."

                fun main() {
                    val thisIsAVeryLongValName = "This is a very, very long String that will break the MaxLineLength"

                    if (thisIsAVeryLongValName.length > "This is not quite as long of a String".length) {
                        println("It's indeed a very long String")
                    }

                    val loremIpsum = getLoremIpsum()

                    println(loremIpsum)

                }

                fun getLoremIpsum() = "Lorem ipsum dolor sit amet, consetetur sadipscing elitr, sed diam nonumy eirmod tempor invidunt ut labore et dolore magna aliquyam erat, sed diam voluptua."
            }
            "#,
        )
    }

    #[test]
    fn should_report_the_package_statement_import_statements_line_and_comments_by_default() {
        assert_eq!(lint_with(super::provider(), "maxLineLength: 60", &long_comments()).len(), 8);
    }

    #[test]
    fn should_report_the_package_statement_import_statements_line_and_comments_if_theyre_enabled() {
        let cfg = "maxLineLength: 60\nexcludePackageStatements: false\nexcludeImportStatements: false\nexcludeCommentStatements: false";
        assert_eq!(lint_with(super::provider(), cfg, &long_comments()).len(), 8);
    }

    #[test]
    fn should_not_report_comments_if_theyre_disabled() {
        assert_eq!(lint_with(super::provider(), "maxLineLength: 60\nexcludeCommentStatements: true", &long_comments()).len(), 5);
    }

    fn long_package_imports_and_line() -> String {
        trim_indent(
            r#"
            package anIncrediblyLongAndComplexPackageNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot

            import java.nio.file.attribute.PosixFileAttributeView

            class Test {
                fun anIncrediblyLongAndComplexMethodNameThatProbablyShouldBeMuchShorterButForTheSakeOfTheTestItsNot() {}
            }
            "#,
        )
    }

    #[test]
    fn should_only_the_function_line_by_default() {
        assert_eq!(lint_with(super::provider(), "maxLineLength: 40", &long_package_imports_and_line()).len(), 1);
    }

    #[test]
    fn should_report_the_package_statement_import_statements_and_line_if_theyre_not_excluded() {
        let cfg = "maxLineLength: 40\nexcludePackageStatements: false\nexcludeImportStatements: false";
        assert_eq!(lint_with(super::provider(), cfg, &long_package_imports_and_line()).len(), 3);
    }

    #[test]
    fn should_report_only_method_if_both_package_and_import_statements_are_disabled() {
        let cfg = "maxLineLength: 40\nexcludePackageStatements: true\nexcludeImportStatements: true";
        let findings = lint_with(super::provider(), cfg, &long_package_imports_and_line());
        assert_eq!(starts(&findings), vec![(6, 1)]);
        assert_eq!((findings[0].end_line, findings[0].end_column), (6, 109));
    }

    #[test]
    fn report_the_correct_lines_on_raw_strings_with_backslash_on_it_issue_5314() {
        let code = trim_indent(
            r#"
            // some other content
            val x = Regex("""
                Text (.*?)\(in parens\) this is too long to be valid.
                The regex/raw string continues down another line      .
            """.trimIndent())
            // that is the right length
            "#,
        );
        let findings = lint_with(super::provider(), "maxLineLength: 30\nexcludeRawStrings: false", &code);
        assert_eq!(text_locations(&findings), vec![(40, 97), (98, 157)]);
    }

    #[test]
    fn report_the_correct_lines_on_raw_strings_with_backslash_on_it_2_issue_5314() {
        let code = trim_indent(
            r#"
            // some other content
            val x = "Foo".matches("""...too long\(parens\) and some more""".toRegex())
            // that is the right length
            "#,
        );
        let findings = lint_with(super::provider(), "maxLineLength: 30\nexcludeRawStrings: false", &code);
        assert_eq!(text_locations(&findings), vec![(22, 96)]);
    }

    #[test]
    fn report_the_correct_lines_on_interpolated_strings_issue_5314() {
        let code = trim_indent(
            r#"
            interface TaskContainer {
                fun register(name: String, block: Number.() -> Unit = {})
            }
            interface Project {
                val tasks: TaskContainer
            }
            fun repros(project: Project) {
                val part = "name".capitalize()
                project.tasks.register("shortName${part}WithSuffix")
                project.tasks.register("veryVeryVeryVeryVeryVeryLongName${part}WithSuffix1")
                project.tasks.register("veryVeryVeryVeryVeryVeryLongName${part}WithSuffix2") {
                    this.toByte()
                }
                project.tasks
                    .register("veryVeryVeryVeryVeryVeryLongName${part}WithSuffix3") {
                    this.toByte()
                }
            }
            "#,
        );
        let findings = lint_with(super::provider(), "maxLineLength: 65", &code);
        assert_eq!(
            text_locations(&findings),
            vec![
                text_location_of(&code, "    project.tasks.register(\"veryVeryVeryVeryVeryVeryLongName${part}WithSuffix1\")"),
                text_location_of(&code, "    project.tasks.register(\"veryVeryVeryVeryVeryVeryLongName${part}WithSuffix2\") {"),
                text_location_of(&code, "        .register(\"veryVeryVeryVeryVeryVeryLongName${part}WithSuffix3\") {"),
            ]
        );
    }

    #[test]
    fn should_not_report_for_long_markdown_url_in_kdoc() {
        let code = trim_indent(
            "
            /**
            * This is doc with markdown url See: [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications)
            * [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications)
            * [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications).
            * [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications),
            */
            class Test
            ",
        );
        assert!(lint_with(super::provider(), "maxLineLength: 60", &code).is_empty());
    }

    #[test]
    fn should_not_report_for_long_markdown_url_in_comments() {
        let code = trim_indent(
            "
            // This is doc with markdown url See: [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications)
            // [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications)
            // [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications \"With title\")
            class Test
            ",
        );
        assert!(lint_with(super::provider(), "maxLineLength: 60", &code).is_empty());
    }

    #[test]
    fn should_report_for_wrong_formatted_long_markdown_url_in_comments() {
        let code = trim_indent(
            "
            /**
            * This is doc with markdown url See: [Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications
            * [Maven Publish Plugin | Publications(https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications)
            * Maven Publish Plugin | Publications](https://docs.gradle.org/current/userguide/publishing_maven.html#publishing_maven:publications \"With title\")
            */
            class Test
            ",
        );
        assert_eq!(lint_with(super::provider(), "maxLineLength: 60", &code).len(), 3);
    }

    #[test]
    fn should_not_report_for_long_reference_url_in_kdoc() {
        let code = trim_indent(
            r#"
            class Test {
                /**
                * [Maven Publish Plugin | Publications][funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong]
                * [Maven Publish Plugin | Publications] [funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong]
                * [funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong]
                * [funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong].
                * [funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong],
                */
                fun funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong() {
                    /*no-op*/
                }
            }
            "#,
        );
        assert_eq!(lint_with(super::provider(), "maxLineLength: 60", &code).len(), 1);
    }

    #[test]
    fn should_report_for_wrong_formatted_long_reference_url_in_comments() {
        let code = trim_indent(
            r#"
            class Test {
                /**
                * [funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVery VeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong]
                * [funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong ]
                */
                fun funNameWhichIsVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryVeryLong() {
                    /*no-op*/
                }
            }
            "#,
        );
        assert_eq!(lint_with(super::provider(), "maxLineLength: 60", &code).len(), 3);
    }

    #[test]
    fn java_url() {
        assert!(super::is_java_url("https://example.com/a?b=c#d"));
        assert!(!super::is_java_url("https://example.com/a b"));
        assert!(!super::is_java_url("foo://bar"));
        assert!(!super::is_java_url("https://example.com/a|b"));
    }
}
