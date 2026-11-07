//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/MayBeConstant.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MayBeConstant",
            rule_set: "style",
            description: "Usage of `vals` that can be `const val` detected.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(MayBeConstant { meta: meta.clone() }),
    }
}

struct MayBeConstant {
    meta: RuleMeta,
}

impl Rule for MayBeConstant {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let mut top_level_constants: Option<Vec<&str>> = None;
        for &property in ctx.nodes(PROPERTY) {
            if !may_be_const_candidate(t, property) {
                continue;
            }
            let Some(initializer) = t.initializer(property) else { continue };
            // detekt collects the `const` names of the file (`visitKtFile`) and of the enclosing
            // (non-literal) objects (`visitObjectDeclaration`, a stack while visiting). Properties
            // inside object literals are never visited.
            let mut constants = top_level_constants.get_or_insert_with(|| const_names(t, t.children(NodeId::ROOT))).clone();
            let mut in_object_literal = false;
            for object in t.ancestors(property).filter(|a| t.kind(*a) == OBJECT_DECLARATION) {
                if t.is_object_literal(object) {
                    in_object_literal = true;
                    break;
                }
                if let Some(body) = t.class_body(object) {
                    constants.extend(const_names(t, t.children(body)));
                }
            }
            if in_object_literal || !is_constant_expression(t, initializer, &constants) {
                continue;
            }
            let name = t.name(property).unwrap_or("<no name provided>");
            let ident = t.name_or_self(property);
            let (start, end) = (t.node(ident).start, t.node(ident).end);
            ctx.report_range(property, start, end, format!("{name} can be a `const val`."));
        }
    }
}

/// Names of the `const` properties among `declarations`.
fn const_names(t: &SyntaxTree, declarations: impl Iterator<Item = NodeId>) -> Vec<&str> {
    declarations.filter(|d| t.kind(*d) == PROPERTY && t.has_modifier(*d, CONST_KEYWORD)).filter_map(|d| t.name(d)).collect()
}

/// Everything of `canBeConst` except the initializer check.
fn may_be_const_candidate(t: &SyntaxTree, property: NodeId) -> bool {
    let cannot_be_constant = t.is_local(property)
        || t.is_var(property)
        || t.has_modifier(property, ACTUAL_KEYWORD)
        || t.property_accessor(property, true).is_some()
        || t.has_modifier(property, CONST_KEYWORD)
        || t.is_override(property);
    // `isInObject`: not top level and not a member of an object declaration.
    let is_in_object = !t.is_top_level(property)
        && t.containing_class_or_object(property).is_none_or(|c| t.kind(c) != OBJECT_DECLARATION);
    let annotations = t.annotation_entries(property);
    let is_jvm_field = !annotations.is_empty() && !annotations.iter().any(|a| t.node_text(*a) == "@JvmField");
    !(cannot_be_constant || is_in_object || is_jvm_field)
}

fn is_constant_expression(t: &SyntaxTree, expr: NodeId, constants: &[&str]) -> bool {
    match t.kind(expr) {
        STRING_TEMPLATE => !t.has_interpolation(expr),
        BOOLEAN_CONSTANT | INTEGER_CONSTANT | CHARACTER_CONSTANT | FLOAT_CONSTANT => true,
        _ if constants.contains(&t.node_text(expr)) => true,
        BINARY_EXPRESSION => {
            matches!(t.operation_token(expr), Some(PLUS | MINUS | MUL | DIV | PERC))
                && t.binary_left(expr).is_some_and(|l| is_constant_expression(t, l, constants))
                && t.binary_right(expr).is_some_and(|r| is_constant_expression(t, r, constants))
        }
        PARENTHESIZED => t.first_expression_child(expr).is_some_and(|e| is_constant_expression(t, e, constants)),
        _ => false,
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/MayBeConstantSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, starts, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn is_a_valid_constant() {
        assert!(check("object Something {\n    const val X = 42\n}").is_empty());
    }

    #[test]
    fn is_const_vals_in_object() {
        assert!(check("object Test {\n    const val TEST = \"Test\"\n}").is_empty());
    }

    #[test]
    fn isconst_vals_in_companion_objects() {
        let code = r#"
            class Test {
                companion object {
                    const val B = 1
                }
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_const_vals_that_use_other_const_vals() {
        let code = r#"
            object Something {
                const val A = 0
            }

            class Test {
                companion object {
                    const val B = Something.A + 1
                }
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_none_const_val_candidates() {
        let code = r#"
            object Something {
                const val a = 0
            }
            val p = Pair(Something.a, Something.a + Something.a)
            val p2 = emptyList<Int>().plus(Something.a)
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn is_a_simple_val() {
        assert_eq!(starts(&check("val x = 1")), [(1, 5)]);
    }

    #[test]
    fn is_a_simple_jvm_field_val() {
        assert_eq!(starts(&check("@JvmField val x = 1")), [(1, 15)]);
    }

    #[test]
    fn is_a_field_in_an_object() {
        let code = r#"
            object Test {
                @JvmField val test = "Test"
            }
        "#;
        assert_eq!(starts(&check(code)), [(2, 19)]);
    }

    #[test]
    fn reports_vals_in_companion_objects() {
        let code = r#"
            class Test {
                companion object {
                    val b = 1
                }
            }
        "#;
        assert_eq!(starts(&check(code)), [(3, 13)]);
    }

    #[test]
    fn is_a_constant_binary_expression() {
        let code = r#"
            object Something {
                const val one = 1
                val two = one * 2
            }
        "#;
        assert_eq!(starts(&check(code)), [(3, 9)]);
    }

    #[test]
    fn is_a_constant_binary_expression_in_a_companion_object() {
        let code = r#"
            class Test {
                companion object {
                    const val one = 1
                    val two = one * 2
                }
            }
        "#;
        assert_eq!(starts(&check(code)), [(4, 13)]);
    }

    #[test]
    fn is_a_nested_constant_binary_expression() {
        let code = r#"
            object Something {
                const val one = 1
                val two = one * 2 + 1
            }
        "#;
        assert_eq!(starts(&check(code)), [(3, 9)]);
    }

    #[test]
    fn is_a_nested_constant_parenthesised_expression() {
        let code = r#"
            object Something {
                const val one = 1
                val two = one * (2 + 1)
            }
        "#;
        assert_eq!(starts(&check(code)), [(3, 9)]);
    }

    #[test]
    fn reports_vals_that_use_other_const_vals() {
        let code = r#"
            object Something {
                const val a = 0

                @JvmField
                val b = a + 1
            }
        "#;
        assert_eq!(starts(&check(code)), [(5, 9)]);
    }

    #[test]
    fn reports_concatenated_string_vals() {
        let code = r#"
            object Something {
                private const val A = "a"
                private val B = A + "b"
            }
        "#;
        assert_eq!(starts(&check(code)), [(3, 17)]);
    }

    #[test]
    fn does_not_report_arrays() {
        assert!(check("val arr = arrayOf(\"a\", \"b\")").is_empty());
    }

    #[test]
    fn is_a_var() {
        assert!(check("var test = 1").is_empty());
    }

    #[test]
    fn has_a_getter() {
        assert!(check("val withGetter get() = 42").is_empty());
    }

    #[test]
    fn is_initialized_to_null() {
        assert!(check("val test = null").is_empty());
    }

    #[test]
    fn is_a_jvm_field_in_a_class() {
        let code = r#"
            class Test {
                @JvmField val a = 3
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn has_some_annotation() {
        let code = r#"
            annotation class A

            @A val a = 55
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn overrides_something() {
        let code = r#"
            interface Base {
                val property: Int
            }

            object Derived : Base {
                override val property = 1
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_detect_just_a_dollar_as_interpolation() {
        assert_eq!(lint(super::provider(), r#" val hasDollar = "$" "#).len(), 1);
    }

    #[test]
    fn does_not_report_interpolated_strings() {
        let code = r#"
            class AnotherClass {
                companion object {
                    const val staticVariable = ""
                }
            }
            object Something {
                val const = "${AnotherClass::class.java.name}.EXTRA_DETAILS"
                private val A = "asdf=${AnotherClass.staticVariable}"
            }
            var test_var = "test"
            var code = """object Test { val TEST = "Test $test_var"}"""
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_vals_inside_anonymous_object_declaration() {
        let code = r#"
            fun main() {
                val versions = object {
                    val prop = ""
                }
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_actual_vals() {
        assert!(lint(super::provider(), r#"actual val abc123 = "abc123" "#).is_empty());
    }

    #[test]
    fn reports_the_const_val_candidates() {
        let code = r#"
            object Root {
                const val ROOT_CONST = 1
                object A1 {
                    val ACONST = ROOT_CONST + 1
                    const val ACONST_1 = 1
                    object B1 {
                        val BCONST = ACONST_1 + 1
                    }
                }
                object A2 {
                    val ACONST = ROOT_CONST + 1
                }
            }
        "#;
        assert_eq!(starts(&check(code)), [(4, 13), (7, 17), (11, 13)]);
    }
}
