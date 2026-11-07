//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/UnnecessaryInitOnArray.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::{unquote, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const MESSAGE: &str = "Unnecessary lambda builder returning default value. Use constructor without lambda.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryInitOnArray",
            rule_set: "performance",
            description: "Flags array constructors that use lambda builders returning the same default value when the default initialization would produce the same result.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryInitOnArray { meta: meta.clone() }),
    }
}

/// `arrayTypeDefaultPatterns`: texts of lambda results equal to the array's default value.
fn default_patterns(array_class_name: &str) -> Option<&'static [&'static str]> {
    Some(match array_class_name {
        "IntArray" => &["0", "0.toInt()"],
        "UIntArray" => &["0u", "0.toUInt()"],
        "FloatArray" => &["0F", "0.0F", "0f", "0.0f", "0.toFloat()"],
        "LongArray" => &["0L", "0l", "0.toLong()"],
        "ULongArray" => &["0uL", "0.toULong()"],
        "ShortArray" => &["0.toShort()", "0"],
        "UShortArray" => &["0.toUShort()", "0"],
        "BooleanArray" => &["false"],
        "ByteArray" => &["0.toByte()", "0"],
        "UByteArray" => &["0.toUByte()", "0u"],
        "DoubleArray" => &["0.0", "0.toDouble()"],
        "CharArray" => &[r"'\u0000'", "'\u{0000}'", "0.toChar()"],
        _ => return None,
    })
}

struct UnnecessaryInitOnArray {
    meta: RuleMeta,
}

impl Rule for UnnecessaryInitOnArray {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            // `getCallNameExpression()?.getReferencedName()`
            let Some(callee) = t.callee_expression(call).filter(|c| t.kind(*c) == REFERENCE_EXPRESSION) else { continue };
            let Some(patterns) = default_patterns(unquote(t.node_text(callee))) else { continue };
            let lambda = t
                .value_arguments(call)
                .into_iter()
                .filter_map(|a| t.argument_expression(a))
                .find(|e| t.kind(*e) == LAMBDA_EXPRESSION);
            let Some(body) = lambda.and_then(|l| t.body_expression(l)) else { continue };
            let statements = t.block_statements(body);
            // More than one statement is considered to have side effects.
            if statements.len() > 1 {
                continue;
            }
            let returned = statements.last().copied().unwrap_or(body);
            if patterns.contains(&t.node_text(returned).trim()) {
                ctx.report(call, MESSAGE);
            }
        }
    }
}

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/UnnecessaryInitOnArraySpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    const DEFAULT_VALUE_TEST_CASES: [(&str, &str); 21] = [
        ("IntArray", "0"),
        ("IntArray", "0.toInt()"),
        ("UIntArray", "0u"),
        ("UIntArray", "0.toUInt()"),
        ("FloatArray", "0F"),
        ("FloatArray", "0.0F"),
        ("FloatArray", "0f"),
        ("FloatArray", "0.0f"),
        ("FloatArray", "0.toFloat()"),
        ("LongArray", "0L"),
        ("LongArray", "0.toLong()"),
        ("ULongArray", "0uL"),
        ("ULongArray", "0.toULong()"),
        ("BooleanArray", "false"),
        ("ByteArray", "0.toByte()"),
        ("ByteArray", "0"),
        ("UByteArray", "0.toUByte()"),
        ("UByteArray", "0u"),
        ("CharArray", r"'\u0000'"),
        ("CharArray", "'\u{0000}'"),
        ("CharArray", "0.toChar()"),
    ];

    const NON_DEFAULT_VALUE_TEST_CASES: [(&str, &str); 9] = [
        ("IntArray", "1"),
        ("UIntArray", "1u"),
        ("LongArray", "1L"),
        ("ULongArray", "1uL"),
        ("BooleanArray", "true"),
        ("ByteArray", "1.toByte()"),
        ("UByteArray", "1.toUByte()"),
        ("DoubleArray", "1.0"),
        ("CharArray", "'A'"),
    ];

    #[test]
    fn cases_with_default_values() {
        for (array_type, default_value) in DEFAULT_VALUE_TEST_CASES {
            let code = format!("val a = {array_type}(10) {{ {default_value} }}");
            assert_eq!(count(&code), 1, "reports {array_type} with lambda returning {default_value}");
        }
    }

    #[test]
    fn cases_without_init() {
        for (array_type, _) in DEFAULT_VALUE_TEST_CASES {
            let code = format!("val a = {array_type}(10)");
            assert_eq!(count(&code), 0, "does not report {array_type} without lambda");
        }
    }

    #[test]
    fn cases_without_default_values() {
        for (array_type, value) in NON_DEFAULT_VALUE_TEST_CASES {
            let code = format!("val a = {array_type}(10) {{ {value} }}");
            assert_eq!(count(&code), 0, "does not report {array_type} with lambda returning {value}");
        }
    }

    #[test]
    fn side_effects_detection_does_not_report_when_lambda_has_side_effects_with_println() {
        let code = r#"
            val a = IntArray(10) {
                println("side effect")
                0
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn side_effects_detection_does_not_report_when_lambda_has_side_effects_with_multiple_statements() {
        let code = r#"
            val a = IntArray(10) {
                val x = 5
                println(x)
                0
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn side_effects_detection_does_not_report_when_multiple_statements_are_in_same_line() {
        let code = r#"
            val a = IntArray(10) {
                println(""); 0
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn side_effects_detection_does_not_report_when_lambda_has_side_effects_with_function_call() {
        let code = r#"
            fun sideEffect() = println("test")
            val a = IntArray(10) {
                sideEffect()
                0
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn edge_cases_does_not_report_non_array_constructor_calls() {
        assert_eq!(count("val a = ArrayList<Int>(10)"), 0);
    }

    #[test]
    fn edge_cases_does_not_report_when_lambda_returns_different_value() {
        assert_eq!(count("val a = IntArray(10) { it }"), 0);
    }

    #[test]
    fn edge_cases_does_not_report_when_lambda_returns_calculated_value() {
        assert_eq!(count("val a = IntArray(10) { it * 2 }"), 0);
    }

    #[test]
    fn edge_cases_does_not_report_when_lambda_returns_variable() {
        let code = r#"
            val defaultValue = 0
            val a = IntArray(10) { defaultValue }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn reports_multiple_violations_in_same_file() {
        let code = r#"
            val a = IntArray(10) { 0 }
            val b = FloatArray(10) { 0F }
            val c = BooleanArray(10) { false }
        "#;
        assert_eq!(count(code), 3);
    }

    #[test]
    fn reports_violations_in_function_calls() {
        let code = r#"
            fun createArray(): IntArray {
                return IntArray(10) { 0 }
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn reports_violations_in_class_properties() {
        let code = r#"
            class Test {
                val array = IntArray(10) { 0 }
            }
        "#;
        assert_eq!(count(code), 1);
    }
}
