//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/DataClassContainsFunctions.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DataClassContainsFunctions",
            rule_set: "style",
            description: "Data classes should mainly be used to store data and should not have any extra functions (Compiler will automatically generate equals, toString and hashCode functions).",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(DataClassContainsFunctions {
                meta: meta.clone(),
                conversion_function_prefix: config.str_list_or("conversionFunctionPrefix", &["to"]),
                allow_operators: config.bool_or("allowOperators", false),
            })
        },
    }
}

struct DataClassContainsFunctions {
    meta: RuleMeta,
    conversion_function_prefix: Vec<String>,
    allow_operators: bool,
}

impl Rule for DataClassContainsFunctions {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if !t.is_data(class) {
                continue;
            }
            for function in t.body_declarations(class).into_iter().filter(|d| t.kind(*d) == FUN) {
                if t.is_override(function) {
                    continue;
                }
                let function_name = t.name(function);
                if function_name.is_some_and(|n| self.conversion_function_prefix.iter().any(|p| n.starts_with(p.as_str()))) {
                    continue;
                }
                if self.allow_operators && t.has_modifier(function, OPERATOR_KEYWORD) {
                    continue;
                }
                let message = format!(
                    "The data class {} contains functions which are not registered conversion functions. The offending method is called {}",
                    t.name(class).unwrap_or("null"),
                    function_name.unwrap_or("null")
                );
                let n = *t.node(t.name_or_self(function));
                ctx.report_range(function, n.start, n.end, message);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/DataClassContainsFunctionsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    const FLAGGED: &str = r#"
        data class C(val s: String) {
            fun f() {}

            data class Nested(val i: Int) {
                fun toConversion() = C(i.toString())
            }
        }
    "#;

    const OPERATORS: &str = r#"
        data class Vector2(val x: Float, val y: Float) {
            operator fun plus(other: Vector2): Vector2 = Vector2(x + other.x, y + other.y)
        }
    "#;

    #[test]
    fn reports_valid_data_class_with_conversion_function() {
        assert_eq!(lint(super::provider(), &trim_indent(FLAGGED)).len(), 1);
    }

    #[test]
    fn reports_valid_data_class_without_conversion_function() {
        assert_eq!(lint_with(super::provider(), "conversionFunctionPrefix: []", &trim_indent(FLAGGED)).len(), 2);
    }

    #[test]
    fn reports_operators_if_not_allowed_by_default() {
        assert_eq!(lint(super::provider(), &trim_indent(OPERATORS)).len(), 1);
    }

    #[test]
    fn reports_operators_if_not_allowed() {
        assert_eq!(lint_with(super::provider(), "allowOperators: false", &trim_indent(OPERATORS)).len(), 1);
    }

    #[test]
    fn does_not_report_operators_if_allowed() {
        assert!(lint_with(super::provider(), "allowOperators: true", &trim_indent(OPERATORS)).is_empty());
    }

    #[test]
    fn does_not_report_a_data_class_without_a_function() {
        assert!(lint(super::provider(), "data class C(val i: Int)").is_empty());
    }

    #[test]
    fn does_not_report_a_non_data_class_without_a_function() {
        let code = r#"
            class C {
                fun f() {}
            }
        "#;
        assert!(lint(super::provider(), &trim_indent(code)).is_empty());
    }

    #[test]
    fn does_not_report_a_data_class_with_overridden_functions() {
        let code = r#"
            data class C(val i: Int) {

                override fun hashCode(): Int {
                    return super.hashCode()
                }

                override fun equals(other: Any?): Boolean {
                    return super.equals(other)
                }

                override fun toString(): String {
                    return super.toString()
                }
            }
        "#;
        assert!(lint(super::provider(), &trim_indent(code)).is_empty());
    }
}
