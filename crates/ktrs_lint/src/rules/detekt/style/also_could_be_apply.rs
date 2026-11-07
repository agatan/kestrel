//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/AlsoCouldBeApply.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "When an `also` block contains only `it`-started expressions, simplify it to the `apply` block.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AlsoCouldBeApply",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(AlsoCouldBeApply { meta: meta.clone() }),
    }
}

struct AlsoCouldBeApply {
    meta: RuleMeta,
}

impl Rule for AlsoCouldBeApply {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(callee) = t.callee_expression(call).filter(|c| t.node_text(*c) == "also") else { continue };
            let lambda = match t.lambda_arguments(call)[..] {
                [arg] => t.lambda_argument_expression(arg),
                _ => None,
            };
            let lambda = lambda.or_else(|| match t.value_arguments(call)[..] {
                [arg] => t.argument_expression(arg).filter(|e| t.kind(*e) == LAMBDA_EXPRESSION),
                _ => None,
            });
            let Some(body) = lambda.and_then(|l| t.body_expression(l)) else { continue };
            let statements = t.block_statements(body);
            let all_it_started = statements.iter().all(|s| {
                matches!(t.kind(*s), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
                    && t.receiver_expression(*s).is_some_and(|r| t.node_text(r) == "it")
            });
            if !statements.is_empty() && all_it_started {
                ctx.report(callee, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/AlsoCouldBeApplySpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn does_not_report_when_no_also_is_used() {
        let code = r#"
            fun f(a: Int) {
                a.let {
                    it.plus(5)
                    it.minus(10)
                }
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn reports_an_also_where_only_it_is_used_in_block() {
        let code = r#"
            fun f(a: Int) {
                a.also {
                    it.plus(5)
                }
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn report_is_focused_on_also_keyword() {
        let code = r#"
            fun f(a: Int) {
                a.also {
                    it.plus(5)
                }
            }
        "#;
        let findings = check(code);
        assert_eq!(findings.len(), 1);
        assert_eq!((findings[0].line, findings[0].column, findings[0].end_line, findings[0].end_column), (2, 7, 2, 11));
    }

    #[test]
    fn reports_an_also_on_nullable_type() {
        let code = r#"
            fun f(a: Int?) {
                a?.also {
                    it.plus(5)
                }
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_an_also_with_lambda_passed_as_argument_in_parenthesis() {
        let code = r#"
            fun f(a: Int?) {
                a?.also({
                    it.plus(5)
                })
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn does_not_report_if_it_is_not_used_in_also() {
        let code = r#"
            fun f(a: Int?, b: Int) {
                a?.also {
                    b.plus(5)
                }
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_if_it_is_renamed() {
        let code = r#"
            fun f(x: Int, y: Int) {
                x.also { named ->
                    named.plus(5)
                    named.minus(y)
                }
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_report_if_it_is_on_one_line_separated_by_semicolon() {
        let code = r#"
            fun f(a: Int) {
                a.also { it.plus(5); it.minus(10) }
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn detect_violation_in_also_nested_in_also() {
        let code = r#"
            fun f(a: Int) {
                a.also { x -> x.also { it.plus(10) } }
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn does_not_report_when_all_statements_are_not_it_started_expressions() {
        let code = r#"
            fun test(foo: Foo) {
                foo.also {
                    it.bar()
                    println(it)
                    it.baz()
                }
            }

            class Foo {
                fun bar() {}
                fun baz() {}
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_when_no_statements() {
        let code = r#"
            fun test(foo: Foo) {
                foo.also {
                }
            }

            class Foo
        "#;
        assert!(check(code).is_empty());
    }
}
