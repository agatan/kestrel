//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyElseBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyElseBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyElseBlock { meta: meta.clone() }),
    }
}

struct EmptyElseBlock {
    meta: RuleMeta,
}

impl Rule for EmptyElseBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &if_ in ctx.nodes(IF) {
            match t.if_else(if_) {
                Some(else_) => empty_rule::report_if_empty_block(ctx, Some(else_), empty_rule::DEFAULT_MESSAGE),
                // Like detekt, this also fires for an `if` without `else` that is followed by `;`.
                None => {
                    if empty_rule::is_followed_by_lone_semicolon(t, if_) {
                        ctx.report(if_, "This else block is empty and can be removed.");
                    }
                }
            }
        }
    }
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyElseBlockSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_empty_else_block() {
        let code = r#"
            fun f() {
                val i = 0
                if (i == 0) {
                    println(i)
                } else {

                }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_empty_else_blocks_with_trailing_semicolon() {
        let code = r#"
            fun f() {
                val i = 0
                if (i == 0) {
                    println(i)
                } else ;
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_empty_else_with_trailing_semicolon_on_new_line() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) {
                    println(i)
                } else
                ;
                i++
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_empty_else_with_trailing_semicolon_and_braces() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) {
                    println()
                } else; {
                }
                i++
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_nonempty_else_with_braces() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) {
                    println(i)
                } else {
                    i++
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nonempty_else_without_braces() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) {
                    println(i)
                } else i++
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nonempty_else_without_braces_but_semicolon() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) {
                    println(i)
                } else i++;
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
