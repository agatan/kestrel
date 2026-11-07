//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyIfBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyIfBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyIfBlock { meta: meta.clone() }),
    }
}

struct EmptyIfBlock {
    meta: RuleMeta,
}

impl Rule for EmptyIfBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &if_ in ctx.nodes(IF) {
            match t.if_then(if_) {
                Some(then) => empty_rule::report_if_empty_block(ctx, Some(then), empty_rule::DEFAULT_MESSAGE),
                None => {
                    if empty_rule::is_followed_by_lone_semicolon(t, if_) {
                        ctx.report(if_, "This if block is empty and can be removed.");
                    }
                }
            }
        }
    }
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyIfBlockSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_empty_if_with_trailing_semicolon() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0);
                i++
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_empty_if_with_trailing_semicolon_on_new_line() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0)
                ;
                i++
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_empty_if_with_trailing_semicolon_and_braces() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0); {
                }
                i++
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_nonempty_if_with_braces() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) {
                    i++
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nonempty_if_without_braces() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) i++
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nonempty_if_without_braces_but_semicolon() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) i++;
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_empty_if_but_nonempty_else() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) ;
                else i++
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_empty_if_and_else_if_but_nonempty_else() {
        let code = r#"
            fun f() {
                var i = 0
                if (i == 0) ;
                else if (i == 1) ;
                else i++
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
