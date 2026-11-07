//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ForbiddenComment.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::util_part1::{kotlin_lines, kt_element_or_parent, trim_indent};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::comments::kdoc::KDoc;
use crate::rules::detekt::common::{invalid_config, values_with_reason, JavaRegex};

const DEFAULT_ERROR_MESSAGE: &str = "This comment contains '%s' that has been defined as forbidden.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ForbiddenComment",
            rule_set: "style",
            description: "Flags a forbidden comment.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let comments = values_with_reason(
                meta,
                config,
                "comments",
                &[
                    ("FIXME:", Some("Forbidden FIXME todo marker in comment, please fix the problem.")),
                    (
                        "STOPSHIP:",
                        Some("Forbidden STOPSHIP todo marker in comment, please address the problem before shipping the code."),
                    ),
                    ("TODO:", Some("Forbidden TODO todo marker in comment, please do the changes.")),
                ],
            )
            .into_iter()
            .map(|v| {
                // `toRegex(setOf(DOT_MATCHES_ALL, MULTILINE))`
                let regex = JavaRegex::new(&format!("(?sm){}", v.value))
                    .unwrap_or_else(|e| invalid_config(meta, "comments", format!("invalid regex {:?}: {e}", v.value)));
                let message = v.reason.unwrap_or_else(|| DEFAULT_ERROR_MESSAGE.replace("%s", &v.value));
                (regex, message)
            })
            .collect();
            let allowed = config.str_or("allowedPatterns", "");
            let allowed_patterns = (!allowed.is_empty()).then(|| {
                JavaRegex::new(&allowed).unwrap_or_else(|e| invalid_config(meta, "allowedPatterns", format!("invalid regex: {e}")))
            });
            Box::new(ForbiddenComment { meta: meta.clone(), comments, allowed_patterns })
        },
    }
}

struct ForbiddenComment {
    meta: RuleMeta,
    /// Forbidden patterns with the finding message (reason or the default message).
    comments: Vec<(JavaRegex, String)>,
    allowed_patterns: Option<JavaRegex>,
}

impl ForbiddenComment {
    fn check_forbidden_comment(&self, ctx: &mut FileContext<'_>, text: &str, element: NodeId, start: u32, end: u32) {
        if self.allowed_patterns.as_ref().is_some_and(|a| a.contains_match_in(text)) {
            return;
        }
        for (regex, message) in &self.comments {
            if regex.contains_match_in(text) {
                ctx.report_range(element, start, end, message.clone());
            }
        }
    }
}

impl Rule for ForbiddenComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `visitComment`: EOL/block/shebang comments (a KDoc is not visited as a PsiComment).
        for kind in [EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT] {
            for &c in ctx.nodes(kind) {
                let n = t.node(c);
                let content = comment_content(t.node_text(c));
                self.check_forbidden_comment(ctx, &content, kt_element_or_parent(t, c), n.start, n.end);
            }
        }
        // `visitKtFile`: every KDocSection.
        for &doc in ctx.nodes(DOC_COMMENT) {
            let element = kt_element_or_parent(t, doc);
            let kdoc = KDoc::of(t, doc);
            for section in kdoc.sections() {
                let (start, end) = section.range();
                self.check_forbidden_comment(ctx, &section.content(), element, start, end);
            }
        }
    }
}

/// detekt `String.getCommentContent()`.
fn comment_content(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("//") {
        return rest.strip_prefix(' ').unwrap_or(rest).to_owned();
    }
    let trimmed = trim_indent_ignoring_first_line(text);
    let lines: Vec<String> = kotlin_lines(&trimmed)
        .map(|(_, full_line)| {
            let trimmed_start = full_line.trim_start();
            let without_start = if let Some(r) = trimmed_start.strip_prefix("/*") {
                r.strip_prefix(' ').unwrap_or(r)
            } else if trimmed_start.starts_with('*') && !trimmed_start.starts_with("*/") {
                let r = &trimmed_start[1..];
                r.strip_prefix(' ').unwrap_or(r)
            } else {
                full_line
            };
            match without_start.strip_suffix("*/") {
                Some(r) => r.strip_suffix(' ').unwrap_or(r).to_owned(),
                None => without_start.to_owned(),
            }
        })
        .skip_while(|l| l.is_empty())
        .collect();
    lines.join("\n")
}

fn trim_indent_ignoring_first_line(text: &str) -> String {
    if !text.contains('\n') {
        return text.to_owned();
    }
    let mut lines = kotlin_lines(text).map(|(_, l)| l);
    let first = lines.next().unwrap_or("");
    let rest = lines.collect::<Vec<_>>().join("\n");
    format!("{first}\n{}", trim_indent(&rest))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ForbiddenCommentSpec.kt
#[cfg(test)]
mod tests {
    use super::comment_content;
    use crate::count_case;
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    fn single_message(cfg: &str, code: &str) -> Vec<String> {
        messages(&lint_with(super::provider(), cfg, code)).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn defaults_report_todo_colon() {
        assert_eq!(
            messages(&lint(super::provider(), "// TODO: I need to fix this.")),
            vec!["Forbidden TODO todo marker in comment, please do the changes."]
        );
    }
    count_case!(defaults_should_not_report_todo_usages, "", "// TODO I need to fix this.", 0);
    count_case!(defaults_report_fix_me, "", "// FIXME: I need to fix this.", 1);
    count_case!(defaults_should_not_report_fixme_usages, "", "// FIXME I need to fix this.", 0);
    #[test]
    fn defaults_report_stop_ship_colon() {
        assert_eq!(
            messages(&lint(super::provider(), "// STOPSHIP: I need to fix this.")),
            vec!["Forbidden STOPSHIP todo marker in comment, please address the problem before shipping the code."]
        );
    }
    count_case!(defaults_should_not_report_stopship_usages, "", "// STOPSHIP I need to fix this.", 0);
    count_case!(defaults_should_report_violation_in_multiline_comment, "", "/*\n TODO: I need to fix this.\n */", 1);
    count_case!(defaults_should_report_violation_in_single_line_block_comment, "", "/*TODO: I need to fix this.*/", 1);
    count_case!(defaults_should_report_violation_in_kdoc, "", r#"
        /**
         * TODO: I need to fix this.
         */
        class A {
            /**
             * TODO: I need to fix this.
             */
        }
    "#, 2);
    count_case!(defaults_should_report_violation_in_star_aligned_comment, "", r#"
        /*
         * TODO: I need to fix this.
         */
        class A
    "#, 1);

    const BANANA: &str = "comments: ['Banana']";
    count_case!(banana_todo_colon, BANANA, "// TODO: I need to fix this.", 0);
    count_case!(banana_fixme_colon, BANANA, "// FIXME: I need to fix this.", 0);
    count_case!(banana_stop_ship_colon, BANANA, "// STOPSHIP: I need to fix this.", 0);
    count_case!(banana_should_report_banana_usages, BANANA, "// Banana.", 1);
    count_case!(banana_should_report_banana_usages_regardless_of_case_sensitive, "comments: ['(?i)bAnAnA']", "// Banana.", 1);

    const ALLOWED: &str = "allowedPatterns: 'Ticket|Task'";
    count_case!(allowed_should_not_report_comment_usages_when_any_one_pattern_is_present, ALLOWED, "// Comment Ticket:234.", 0);
    count_case!(allowed_should_not_report_comment_usages_when_all_patterns_are_present, ALLOWED, "// Comment Ticket:123 Task:456 comment.", 0);

    #[test]
    fn custom_message_is_configured_should_report_a_finding_with_message_custom_message() {
        assert_eq!(single_message("comments: ['Comment']", "// Comment"), vec!["This comment contains 'Comment' that has been defined as forbidden."]);
    }

    #[test]
    fn custom_message_is_not_configured_should_report_a_finding_with_reason() {
        let cfg = "comments:\n  - value: 'Comment'\n    reason: 'Comment is disallowed'";
        assert_eq!(single_message(cfg, "// Comment"), vec!["Comment is disallowed"]);
    }

    const REVIEW: &str = r#"comments: ['STOPSHIP', '^(?i)REVIEW\b']"#;
    count_case!(review_should_not_report_a_finding_when_review_doesnt_match_the_pattern, REVIEW, "// to express in the preview that it's not a normal TextView.", 0);
    #[test]
    fn review_should_report_a_finding_when_stopship_is_present() {
        assert_eq!(
            single_message(REVIEW, "// STOPSHIP to express in the preview that it's not a normal TextView."),
            vec!["This comment contains 'STOPSHIP' that has been defined as forbidden."]
        );
    }
    #[test]
    fn review_should_report_a_finding_when_review_pattern_is_matched_with_comment_with_leading_space() {
        assert_eq!(single_message(REVIEW, "// REVIEW foo -> flag"), vec![r"This comment contains '^(?i)REVIEW\b' that has been defined as forbidden."]);
    }
    #[test]
    fn review_should_report_a_finding_when_review_pattern_is_matched_with_comment_with_out_leading_space() {
        assert_eq!(single_message(REVIEW, "//REVIEW foo -> flag"), vec![r"This comment contains '^(?i)REVIEW\b' that has been defined as forbidden."]);
    }
    count_case!(review_should_report_a_finding_matching_two_patterns, REVIEW, "// REVIEW foo -> flag STOPSHIP", 2);
    count_case!(review_should_report_a_finding_matching_a_pattern_contained_in_the_comment, REVIEW, "// foo STOPSHIP bar", 1);
    count_case!(review_should_report_a_finding_matching_a_pattern_contained_in_multiple_single_line_comments, REVIEW, r#"
        // foo STOPSHIP bar
        // foo STOPSHIP bar
        // foo STOPSHIP bar
    "#, 3);

    const LEADING: &str = "comments: ['^ ']";
    count_case!(indented_should_report_a_finding_when_leading_extra_space_is_not_allowed, LEADING, r#"
        class A {
            //  comment
            val a = 0
        }
    "#, 1);
    count_case!(indented_should_not_report_a_finding_when_leading_extra_space_is_not_allowed_with_no_leading_space, LEADING, r#"
        class A {
            // comment with space in between
            val a = 0
        }
    "#, 0);
    count_case!(indented_should_not_report_a_finding_when_leading_extra_space_is_not_allowed_in_multiline_comment, LEADING, r#"
        class A {
            /*
            * comment with space in between
            * comment with space in between
            */
            val a = 0
        }
    "#, 0);
    count_case!(indented_should_report_a_finding_when_leading_extra_space_is_not_allowed_in_multiline_comment_with_leading_space, LEADING, r#"
        class A {
            /*
            *  comment
            */
            val a = 0
        }
    "#, 1);
    count_case!(indented_should_not_report_a_finding_when_leading_extra_space_is_not_allowed_in_star_aligned_comment, LEADING, r#"
        class A {
            /*
             * comment
             */
            val a = 0
        }
    "#, 0);
    count_case!(indented_should_report_a_finding_when_leading_space_is_not_allowed_in_star_aligned_comment_with_leading_space, LEADING, r#"
        class A {
            /*
             *  comment
             */
            val a = 0
        }
    "#, 1);
    count_case!(indented_should_report_a_finding_when_leading_space_is_not_allowed_in_multiline_block_comment_with_leading_space, "comments: ['^    comment']", r#"
        class A {
            /*
                 comment
             */
            val a = 0
        }
    "#, 1);
    count_case!(indented_should_report_a_finding_when_negative_leading_space_is_not_allowed_in_multiline_block_comment_with_leading_space, "comments: ['^comment']", r#"
        class A {
            /*
          comment
             */
            val a = 0
        }
    "#, 1);
    count_case!(indented_should_report_a_finding_start_space_contained_in_a_single_line_comment, "comments: ['^ foo']", r#"
        class a {
            fun test() {
                //  foo
                val a = 0
            }
        }
    "#, 1);
    count_case!(indented_should_not_report_when_not_finding_start_contained_in_a_single_line_comment, "comments: ['^ foo']", r#"
        class a {
            fun test() {
                // foo
                val a = 0
            }
        }
    "#, 0);
    count_case!(indented_should_report_a_finding_when_whole_comment_is_not_allowed, "comments: ['stopship']", r#"
        class A {
            // stopship
            val a = 0
        }
    "#, 1);

    count_case!(mixed_should_report_a_finding_in_trailing_single_line_comment, "comments: ['TODO']", "fun f() {} // TODO implement", 1);
    count_case!(mixed_should_report_a_finding_when_multiline_comment_exists_before_code, "comments: ['public']", r#"
        class A {
            /*public*/ fun f() {}
        }
    "#, 1);
    count_case!(mixed_should_report_a_finding_when_multiline_comment_exists_inside_code, "comments: ['^: .+$']", r#"
        class A {
            fun f() /*: String*/ {}
        }
    "#, 1);
    count_case!(mixed_should_report_a_finding_when_multiline_comment_exists_after_code, "comments: ['^error']", r#"
        class A {
            fun f(): String = /*error("foo")*/
                TODO()
        }
    "#, 1);
    count_case!(mixed_should_report_a_finding_when_kdoc_comment_exists_before_code, "comments: ['public']", r#"
        class A {
            /**public*/ fun f() {}
        }
    "#, 1);
    count_case!(mixed_should_report_a_finding_when_kdoc_comment_exists_inside_code, "comments: ['^: .+$']", r#"
        class A {
            fun f() /**: String*/ {}
        }
    "#, 1);
    count_case!(mixed_should_report_a_finding_when_kdoc_comment_exists_after_code, "comments: ['^error']", r#"
        class A {
            fun f(): String = /**error("foo")*/
                TODO()
        }
    "#, 1);

    const FOO_BAR: &str = "/*\n * foo bar\n * baz qux\n */";
    count_case!(regex_should_report_a_finding_at_the_beginning_of_lines, "comments: ['^baz']", FOO_BAR, 1);
    count_case!(regex_should_not_report_a_finding_at_the_beginning_of_lines_when_the_flag_is_off, "comments: ['(?-m)^baz']", FOO_BAR, 0);
    count_case!(regex_should_report_a_finding_at_the_end_of_lines, "comments: ['bar$']", FOO_BAR, 1);
    count_case!(regex_should_not_report_a_finding_at_the_end_of_lines_when_flag_is_off, "comments: ['(?-m)bar$']", FOO_BAR, 0);
    count_case!(regex_should_report_a_finding_at_the_beginning_of_a_comment_1, "comments: ['^foo']", FOO_BAR, 1);
    count_case!(regex_should_report_a_finding_at_the_beginning_of_a_comment_2, r"comments: ['\Afoo']", FOO_BAR, 1);
    count_case!(regex_should_report_a_finding_at_the_end_of_a_comment_1, "comments: ['qux$']", FOO_BAR, 1);
    count_case!(regex_should_report_a_finding_at_the_end_of_a_comment_2, r"comments: ['qux\Z']", FOO_BAR, 1);
    count_case!(regex_should_report_a_finding_across_lines, "comments: ['^foo.*qux$']", FOO_BAR, 1);
    count_case!(regex_should_not_report_a_finding_across_lines_when_the_flag_is_off, "comments: ['(?-s)^foo.*qux$']", FOO_BAR, 0);
    count_case!(regex_should_report_all_separate_findings_at_once, "comments: ['^foo', '^bar']", "/*\n * foo baz\n * bar qux\n */", 2);

    #[test]
    fn comment_get_content() {
        for (comment, content) in comment_content_cases() {
            assert_eq!(comment_content(&comment), content, "comment {comment:?}");
        }
    }

    fn comment_content_cases() -> Vec<(String, String)> {
        vec![
            ("// comment".to_owned(), "comment".to_owned()),
            ("//  comment".to_owned(), " comment".to_owned()),
            ("//comment".to_owned(), "comment".to_owned()),
            ("// ".to_owned(), "".to_owned()),
            ("//  ".to_owned(), " ".to_owned()),
            ("/* comment */".to_owned(), "comment".to_owned()),
            ("/*  comment  */".to_owned(), " comment ".to_owned()),
            ("/* */".to_owned(), "".to_owned()),
            ("/*  */".to_owned(), "".to_owned()),
            ("/*comment*/".to_owned(), "comment".to_owned()),
            ("/*** comment ***/".to_owned(), "** comment **".to_owned()),
            (trim_indent(r#"
                        /*
                        * good
                        * good
                        */
                    "#), trim_indent(r#"
                        good
                        good
                        
                    "#)),
            (trim_indent(r#"
                        /*
                        *bad
                        * good
                        */
                    "#), trim_indent(r#"
                        bad
                        good
                        
                    "#)),
            (trim_indent(r#"
                        /*
                        *bad
                        *   good
                        */
                    "#), trim_indent(r#"
                        bad
                          good
                        
                    "#)),
            (trim_indent(r#"
                        /*
                        comment
                        * a
                        * b
                        * c*/
                    "#), trim_indent(r#"
                        comment
                        a
                        b
                        c
                    "#)),
            (trim_indent(r#"
                        /*comment
                        * a
                        * b
                        * c*/
                    "#), trim_indent(r#"
                        comment
                        a
                        b
                        c
                    "#)),
            (trim_indent(r#"
                        /*  comment
                        * a
                        * b
                        * c  */
                    "#), trim_indent(r#"
                         comment
                        a
                        b
                        c 
                    "#)),
            (trim_indent(r#"
                        /*
                         * good
                         * good
                         */
                    "#), trim_indent(r#"
                        good
                        good
                        
                    "#)),
            (trim_indent(r#"
                        /*
                         *bad
                         * good
                         */
                    "#), trim_indent(r#"
                        bad
                        good
                        
                    "#)),
            (trim_indent(r#"
                        /*
                         *bad
                         *   good
                         */
                    "#), trim_indent(r#"
                        bad
                          good
                        
                    "#)),
            (trim_indent(r#"
                        /*
                           comment
                         * a
                         * b
                         * c*/
                    "#), trim_indent(r#"
                          comment
                        a
                        b
                        c
                    "#)),
            (trim_indent(r#"
                        /*comment
                         * a
                         * b
                         * c*/
                    "#), trim_indent(r#"
                        comment
                        a
                        b
                        c
                    "#)),
            (trim_indent(r#"
                        /*
                        a
                        b
                        c
                        */
                    "#), trim_indent(r#"
                        a
                        b
                        c
                        
                    "#)),
            (trim_indent(r#"
                        /*
                        a
                        b
    
                        c
                        */
                    "#), trim_indent(r#"
                        a
                        b
    
                        c
                        
                    "#)),
            (trim_indent(r#"
                        /*
                        
                        
                        */
                    "#), trim_indent("")),
            (trim_indent(r#"
                        /*
                        
                        a
                        
                        */
                    "#), "a\n\n".to_owned()),
            (trim_indent(r#"
                        /*
                        
                        
                         */
                    "#), trim_indent("")),
            (trim_indent(r#"
                        /*
                        
                          a
                        
                         */
                    "#), " a\n\n".to_owned()),
            (trim_indent(r#"
                         /*
                        a
                          b
                            c
                          */
                    "#), trim_indent(r#"
                        a
                          b
                            c
                         
                    "#)),
            (trim_indent(r#"
                        /*
                        
                         * a
                        
                         */
                    "#), "a\n\n".to_owned()),
            (trim_indent(r#"
                        /*
                         * foo
                         * bar
                         * baz
                        */
                    "#), trim_indent(r#"
                        foo
                        bar
                        baz
                        
                    "#)),
            (trim_indent(r#"
                        /*
                         * foo
                        * bar
                         * baz
                         */
                    "#), trim_indent(r#"
                        foo
                        bar
                        baz
                        
                    "#)),
            (trim_indent(r#"
                          /*
    
                        a
                         b
                          c
                           d
                           *e
                           * f
                           *  g
                             * h
                            *   i
                           */
                    "#), trim_indent(r#"
                        a
                         b
                          c
                           d
                        e
                        f
                         g
                        h
                          i
                          
                    "#)),
        ]
    }
}
