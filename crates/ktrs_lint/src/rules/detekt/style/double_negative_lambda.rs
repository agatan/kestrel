//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/DoubleNegativeLambda.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{values_with_reason, JavaRegex, ValueWithReason};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DoubleNegativeLambda",
            rule_set: "style",
            description: "Double negative from a function name expressed in the negative (like `takeUnless`) with a lambda block that also contains negation. This is more readable when rewritten using a positive form of the function (like `takeIf`).",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(DoubleNegativeLambda {
                meta: meta.clone(),
                negative_functions: values_with_reason(
                    meta,
                    config,
                    "negativeFunctions",
                    &[("takeUnless", Some("Use `takeIf` instead.")), ("none", Some("Use `all` instead."))],
                ),
                negative_function_name_parts: config.str_list_or("negativeFunctionNameParts", &["not", "non"]),
                split_camel_case: JavaRegex::new("(?<=[a-z])(?=[A-Z])").expect("valid regex"),
            })
        },
    }
}

struct DoubleNegativeLambda {
    meta: RuleMeta,
    negative_functions: Vec<ValueWithReason>,
    negative_function_name_parts: Vec<String>,
    split_camel_case: JavaRegex,
}

impl Rule for DoubleNegativeLambda {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(callee) = t.callee_expression(call).map(|c| t.node_text(c)) else { continue };
            let Some(negative_function) = self.negative_functions.iter().find(|f| f.value == callee) else { continue };
            let Some(lambda_argument) = t.lambda_arguments(call).first().copied() else { continue };

            let mut forbidden = Vec::new();
            self.collect_forbidden_negations(t, lambda_argument, &mut forbidden);
            if forbidden.is_empty() {
                continue;
            }
            let children = forbidden.iter().map(|e| format!("`{}`", t.node_text(*e))).collect::<Vec<_>>().join(", ");
            let recommendation = negative_function.reason.as_deref().unwrap_or("Rewrite in the positive.");
            ctx.report(
                call,
                format!("Double negative through using {children} inside a `{}` lambda. {recommendation}", negative_function.value),
            );
        }
    }
}

impl DoubleNegativeLambda {
    /// `collectDescendantsOfType<KtExpression> { isForbiddenNegation() }`: a recursive PSI visit
    /// that tests each element after its children (postorder).
    fn collect_forbidden_negations(&self, t: &SyntaxTree, id: NodeId, out: &mut Vec<NodeId>) {
        for c in t.children(id) {
            if !t.kind(c).is_token() {
                self.collect_forbidden_negations(t, c, out);
            }
        }
        if self.is_forbidden_negation(t, id) {
            out.push(id);
        }
    }

    fn is_forbidden_negation(&self, t: &SyntaxTree, id: NodeId) -> bool {
        match t.kind(id) {
            OPERATION_REFERENCE => {
                t.first_child(id).is_some_and(|op| matches!(t.kind(op), EXCL | EXCLEQ | EXCLEQEQEQ | NOT_IN | NOT_IS))
            }
            CALL_EXPRESSION => {
                let text = t.node_text(id);
                text == "not()" || self.camel_case_parts(text).any(|part| self.negative_function_name_parts.iter().any(|p| *p == part.to_lowercase()))
            }
            _ => false,
        }
    }

    /// `text.split("(?<=[a-z])(?=[A-Z])".toRegex())`.
    fn camel_case_parts<'a>(&self, text: &'a str) -> impl Iterator<Item = &'a str> {
        let mut bounds: Vec<usize> = self.split_camel_case.regex().find_iter(text).filter_map(Result::ok).map(|m| m.start()).collect();
        bounds.push(text.len());
        let mut last = 0;
        bounds.into_iter().map(move |end| {
            let part = &text[last..end];
            last = end;
            part
        })
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/DoubleNegativeLambdaSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, trim_indent};

    fn check(code: &str) -> Vec<Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn reports_simple_logical_not() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isEven() = this % 2 == 0
            val rand = Random.Default.nextInt().takeUnless { !it.isEven() }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_logical_not_in_binary_expression() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isEven() = this % 2 == 0
            val rand = Random.Default.nextInt().takeUnless { it > 0 && !it.isEven() }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_logical_not_prefixing_brackets() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isEven() = this % 2 == 0
            val rand = Random.Default.nextInt().takeUnless { !(it == 0 || it.isEven()) }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_negation_inside_nested_lambda() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isEven() = this % 2 == 0
            val rand = Random.Default.nextInt().takeUnless { it.isEven().takeIf { i -> !i } ?: false }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_double_nested_negation() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isEven() = this % 2 == 0
            val rand = Random.Default.nextInt().takeUnless { it.isEven().takeUnless { i -> !i } ?: false }
        "#;
        assert_eq!(starts(&check(code)), [(3, 37), (3, 62)]);
    }

    #[test]
    fn reports_function_with_not_in_the_name() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isNotZero() = this != 0
            val rand = Random.Default.nextInt().takeUnless { it.isNotZero() }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_zero_param_function_with_non_in_the_name() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isNonNegative() = 0 < this
            val rand = Random.Default.nextInt().takeUnless { it.isNonNegative() }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_single_param_function_with_non_in_the_name() {
        let code = r#"
            import kotlin.random.Random
            fun Int.isNotGreaterThan(other: Int) = other < this
            val rand = Random.Default.nextInt().takeUnless { it.isNotGreaterThan(0) }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_not_equal() {
        let code = r#"
            import kotlin.random.Random
            val rand = Random.Default.nextInt().takeUnless { it != 0 }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_not_equal_by_reference() {
        let code = r#"
            import kotlin.random.Random
            val rand = Random.Default.nextInt().takeUnless { it !== 0 }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_not_in() {
        let code = r#"
            import kotlin.random.Random
            val rand = Random.Default.nextInt().takeUnless { it !in 1..3 }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_not_is() {
        let code = r#"
            val list = listOf(3, "a", true)
            val maybeBoolean = list.firstOrNull().takeUnless { it !is Boolean }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_use_of_operator_fun_not() {
        let code = r#"
            import kotlin.random.Random
            val rand = Random.Default.nextInt().takeUnless { (it > 0).not() }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn does_not_report_function_with_not_in_part_of_the_name() {
        let code = r#"
            fun String.hasAnnotations() = this.contains("annotations")
            val nonAnnotated = "".takeUnless { it.hasAnnotations() }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_non_null_assert_in_take_unless() {
        assert!(check(r#"val x = "".takeUnless { it!!.isEmpty() }"#).is_empty());
    }

    #[test]
    fn reports_double_negatives_with_none_by_default() {
        assert_eq!(check("val isAllEven = listOf(1, 2, 3).none { it % 2 != 0 }").len(), 1);
    }

    #[test]
    fn reports_negative_function_name_from_config() {
        let code = trim_indent(
            r#"
            fun Int.isEven() = this % 2 == 0
            val isValid = listOf(1, 2, 3).filterNot { !it.isEven() }
            "#,
        );
        let config = "negativeFunctions:\n  - value: 'filterNot'\n    reason: 'Use `filter` instead.'";
        assert_eq!(lint_with(super::provider(), config, &code).len(), 1);
    }

    #[test]
    fn reports_negative_function_name_parts_from_config() {
        let code = trim_indent(
            r#"
            import kotlin.random.Random
            fun Int.isntOdd() = this % 2 == 0
            val rand = Random.Default.nextInt().takeUnless { it.isntOdd() }
            "#,
        );
        assert_eq!(lint_with(super::provider(), "negativeFunctionNameParts: ['isnt']", &code).len(), 1);
    }

    #[test]
    fn reports_multiple_negations_in_message() {
        let code = r#"
            import kotlin.random.Random
            val list: List<Int> = listOf(1, 2, 3)
            val rand = Random.Default.nextInt().takeUnless { it !in list && it != 0 }
        "#;
        let findings = check(code);
        assert_eq!(
            messages(&findings),
            ["Double negative through using `!in`, `!=` inside a `takeUnless` lambda. Use `takeIf` instead."]
        );
        assert_eq!((findings[0].line, findings[0].column, findings[0].end_line, findings[0].end_column), (3, 37, 3, 74));
    }

    #[test]
    fn report_for_negative_function_with_no_positive_counterpart() {
        let code = trim_indent(
            r#"
            fun <T> List<T>.never(predicate: (T) -> Boolean) = this.none(predicate)
            val list = listOf(1, 2, 3)
            val result = list.never { it != 0 }
            "#,
        );
        let findings = lint_with(super::provider(), "negativeFunctions:\n  - value: 'never'", &code);
        assert_eq!(messages(&findings), ["Double negative through using `!=` inside a `never` lambda. Rewrite in the positive."]);
    }
}
