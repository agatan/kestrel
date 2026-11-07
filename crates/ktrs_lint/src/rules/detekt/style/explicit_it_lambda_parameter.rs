//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ExplicitItLambdaParameter.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExplicitItLambdaParameter",
            rule_set: "style",
            description: "Declaring lambda parameters as `it` is redundant.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ExplicitItLambdaParameter { meta: meta.clone() }),
    }
}

struct ExplicitItLambdaParameter {
    meta: RuleMeta,
}

impl Rule for ExplicitItLambdaParameter {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &lambda in ctx.nodes(LAMBDA_EXPRESSION) {
            let params = t.value_parameters(lambda);
            if let [param] = params[..] {
                if t.name(param) != Some("it") {
                    continue;
                }
                let message = if t.type_reference(param).is_none() {
                    "This explicit usage of `it` as the lambda parameter name can be omitted."
                } else {
                    "`it` should not be used as name for a lambda parameter."
                };
                ctx.report(lambda, message);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ExplicitItLambdaParameterSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn reports_when_parameter_type_is_not_declared() {
        let findings = check(
            r#"
            fun f() {
                val digits = 1234.let { it -> listOf(it) }
            }
            "#,
        );
        assert_eq!(messages(&findings), ["This explicit usage of `it` as the lambda parameter name can be omitted."]);
    }

    #[test]
    fn reports_when_parameter_type_is_declared_explicitly() {
        let findings = check(
            r#"
            fun f() {
                val lambda = { it: Int -> it.toString() }
            }
            "#,
        );
        assert_eq!(messages(&findings), ["`it` should not be used as name for a lambda parameter."]);
    }

    #[test]
    fn does_not_report_when_parameter_type_is_declared_explicitly_when_variable_name_is_not_it() {
        let findings = check(
            r#"
            fun f() {
                val lambda = { value: Int -> value.toString() }
            }
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn does_not_report_when_parameter_type_is_declared_explicitly_for_un_inferrable_lambda() {
        let findings = check(
            r#"
            fun f1(): (Int) -> Int {
                return { value: Int -> value.inc() }::invoke
            }

            fun f2(): (Int) -> Int {
                return { value: Int -> value.inc() }::invoke
            }

            fun f3(): (((Int) -> Int) -> Unit) -> (Int) -> Int {
                return { value: Int -> value.inc() }::also
            }
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn does_not_report_when_parameter_type_is_declared_explicitly_for_un_inferrable_lambda_wrapped_in_paren() {
        let findings = check(
            r#"
            fun f(): (Int) -> Int {
                return ({ value: Int -> value.inc() })::invoke
            }
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn does_not_report_implicit_it_parameter_usage() {
        let findings = check(
            r#"
            fun f() {
                val lambda = { i: Int -> i.toString() }
                val digits = 1234.let { lambda(it) }.toList()
                val flat = listOf(listOf(1), listOf(2)).flatMap { it }
            }
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn does_not_report_explicit_it_parameter_usage_in_multiple_parameters() {
        let findings = check(
            r#"
            fun f() {
                val lambda = { it: Int, that: String -> it.toString() + that }
            }
            "#,
        );
        assert!(findings.is_empty());
    }
}
