//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ExplicitItLambdaMultipleParameters.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExplicitItLambdaMultipleParameters",
            rule_set: "style",
            description: "Declaring lambda parameters as `it` is inappropriate.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ExplicitItLambdaMultipleParameters { meta: meta.clone() }),
    }
}

struct ExplicitItLambdaMultipleParameters {
    meta: RuleMeta,
}

impl Rule for ExplicitItLambdaMultipleParameters {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &lambda in ctx.nodes(LAMBDA_EXPRESSION) {
            let params = t.value_parameters(lambda);
            // `nameAsName` is the unquoted name (null for destructuring parameters).
            if params.len() > 1 && params.iter().any(|p| t.name(*p) == Some("it")) {
                ctx.report(lambda, "`it` should not be used as name for a lambda parameter.");
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ExplicitItLambdaMultipleParametersSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn reports_when_parameter_types_are_not_declared() {
        let findings = check(
            r#"
            fun f() {
                val flat = listOf(listOf(1), listOf(2)).mapIndexed { index, it -> it + index }
            }
            "#,
        );
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn reports_when_parameter_types_are_declared_explicitly() {
        let findings = check(
            r#"
            fun f() {
                val lambda = { it: Int, that: String -> it.toString() + that }
            }
            "#,
        );
        assert_eq!(findings.len(), 1);
    }

    #[test]
    fn does_not_report_when_parameter_type_with_is_declared_explicitly_for_multi_params_un_inferrable_lambda() {
        let findings = check(
            r#"
            fun f(): (Int, Int) -> Int {
                return { value: Int, a: Int -> (value + a).inc() }::invoke
            }
            "#,
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn reports_when_parameter_type_with_name_it_when_declared_explicitly_for_multi_params_un_inferrable_lambda() {
        let findings = check(
            r#"
            fun f(): (Int, Int) -> Int {
                return { it: Int, a: Int -> (it + a).inc() }::invoke
            }
            "#,
        );
        assert_eq!(messages(&findings), ["`it` should not be used as name for a lambda parameter."]);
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
    fn does_not_report_explicit_it_parameter_usage_in_one_parameter() {
        let findings = check(
            r#"
            fun f() {
                val digits = 1234.let { it -> listOf(it) }
            }
            "#,
        );
        assert!(findings.is_empty());
    }
}
