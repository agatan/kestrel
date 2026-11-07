//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseArrayLiteralsInAnnotations.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Array literals [...] should be preferred as they are more readable than `arrayOf(...)` expressions.";

const ARRAY_OF_FUNCTIONS: &[&str] = &[
    "booleanArrayOf",
    "charArrayOf",
    "byteArrayOf",
    "shortArrayOf",
    "intArrayOf",
    "longArrayOf",
    "floatArrayOf",
    "doubleArrayOf",
    "ubyteArrayOf",
    "ushortArrayOf",
    "uintArrayOf",
    "ulongArrayOf",
    "arrayOf",
];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UseArrayLiteralsInAnnotations",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UseArrayLiteralsInAnnotations { meta: meta.clone() }),
    }
}

struct UseArrayLiteralsInAnnotations {
    meta: RuleMeta,
}

impl Rule for UseArrayLiteralsInAnnotations {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &entry in ctx.nodes(ANNOTATION_ENTRY) {
            for argument in t.value_arguments(entry) {
                if is_array_of_function_call(t, t.argument_expression(argument)) {
                    ctx.report(argument, DESCRIPTION);
                }
            }
        }
        for &constructor in ctx.nodes(PRIMARY_CONSTRUCTOR) {
            // `containingClass()`: the closest enclosing KtClass.
            if !t.strict_parent_of_kinds(constructor, &[CLASS]).is_some_and(|c| t.is_annotation_class(c)) {
                continue;
            }
            for parameter in t.value_parameters(constructor) {
                if let Some(default) = t.default_value(parameter).filter(|d| is_array_of_function_call(t, Some(*d))) {
                    ctx.report(default, DESCRIPTION);
                }
            }
        }
    }
}

fn is_array_of_function_call(t: &SyntaxTree, expr: Option<NodeId>) -> bool {
    expr.filter(|e| t.kind(*e) == CALL_EXPRESSION)
        .and_then(|call| t.callee_expression(call))
        .is_some_and(|callee| ARRAY_OF_FUNCTIONS.contains(&t.node_text(callee)))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UseArrayLiteralsInAnnotationsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, text_locations, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn finds_an_array_of_usage() {
        let code = r#"
            annotation class Test(val values: Array<String>)
            @Test(arrayOf("value"))
            fun test() = Unit
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn finds_int_array_of_usage() {
        let code = r#"
            annotation class Test(val values: IntArray)

            @Test(intArrayOf(1, 2))
            fun test() {}
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn finds_long_array_of_usage() {
        let code = r#"
            annotation class Test(val values: LongArray)

            @Test(longArrayOf(1, 2))
            fun test() {}
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn finds_array_of_usage_as_default_value() {
        let code = r#"
            annotation class Test(val s: Array<String> = arrayOf("a", "b"))
        "#;
        assert_eq!(text_locations(&check(code)), [(45, 62)]);
    }

    #[test]
    fn expects_bracket_syntax() {
        let code = r#"
            annotation class Test(val values: Array<String>)
            @Test(["value"])
            fun test() = Unit
        "#;
        assert!(check(code).is_empty());
    }
}
