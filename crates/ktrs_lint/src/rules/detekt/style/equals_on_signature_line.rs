//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/EqualsOnSignatureLine.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const MESSAGE: &str = "Equals signs for expression style functions should be on the same line as the signature.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EqualsOnSignatureLine",
            rule_set: "style",
            description: MESSAGE,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(EqualsOnSignatureLine { meta: meta.clone() }),
    }
}

struct EqualsOnSignatureLine {
    meta: RuleMeta,
}

impl Rule for EqualsOnSignatureLine {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            let Some(eq) = t.equals_token(function) else { continue };
            let mut has_line_break = false;
            let mut cur = t.prev_sibling(eq);
            while let Some(s) = cur {
                if !t.kind(s).is_trivia() {
                    break;
                }
                has_line_break |= t.kind(s) == WHITE_SPACE && t.node_text(s).contains('\n');
                cur = t.prev_sibling(s);
            }
            if has_line_break {
                let n = t.node(eq);
                ctx.report_range(function, n.start, n.end, MESSAGE);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/EqualsOnSignatureLineSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn without_return_type_reports_when_the_equals_is_on_a_new_line() {
        assert_eq!(
            count(
                r#"
                fun foo()
                    = 1
                "#
            ),
            1
        );
    }

    #[test]
    fn without_return_type_does_not_report_when_the_equals_is_on_the_same_line() {
        assert_eq!(
            count(
                r#"
                fun foo() = 1

                fun bar() =
                    2
                "#
            ),
            0
        );
    }

    #[test]
    fn with_return_type_reports_when_the_equals_is_on_a_new_line() {
        assert_eq!(
            count(
                r#"
                fun one(): Int
                    = 1

                fun two(
                    foo: String
                )
                    = 2

                fun three(
                    foo: String
                ): Int
                    = 3
                "#
            ),
            3
        );
    }

    #[test]
    fn with_return_type_does_not_report_when_the_equals_is_on_the_same_line() {
        assert_eq!(
            count(
                r#"
                fun one(): Int =
                    1

                fun two()
                    : Int =
                    2

                fun three():
                    Int =
                    3

                fun four(
                    foo: String
                ): Int =
                    4

                fun five(
                    foo: String
                )
                : Int =
                    5

                fun six(
                    foo: String
                )
                :
                Int =
                    6
                "#
            ),
            0
        );
    }

    #[test]
    fn with_where_clause_reports_when_the_equals_is_on_a_new_line() {
        assert_eq!(
            count(
                r#"
                fun <V> one(): Int where V : Number
                    = 1

                fun <V> two(
                    foo: String
                ) where V : Number
                    = 2

                fun <V> three(
                    foo: String
                ): Int
                    where V : Number
                    = 3
                "#
            ),
            3
        );
    }

    #[test]
    fn with_where_clause_does_not_report_when_the_equals_is_on_the_same_line() {
        assert_eq!(
            count(
                r#"
                fun <V> one(): Int where V : Number =
                    1

                fun <V> two() : Int
                    where V : Number =
                    2
                "#
            ),
            0
        );
    }

    #[test]
    fn does_not_report_non_expression_functions() {
        assert_eq!(
            count(
                r#"
                fun foo() {
                }

                fun bar()
                {
                }

                fun baz()
                :
                Unit
                {
                }
                "#
            ),
            0
        );
    }
}
