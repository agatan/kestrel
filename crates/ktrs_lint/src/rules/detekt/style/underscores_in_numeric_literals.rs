//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnderscoresInNumericLiterals.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnderscoresInNumericLiterals",
            rule_set: "style",
            description: "Report missing or invalid underscores in base 10 numbers. Numeric literals should be underscore separated to increase readability.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UnderscoresInNumericLiterals {
                meta: meta.clone(),
                acceptable_length: config.int_or("acceptableLength", 4),
                allow_non_standard_grouping: config.bool_or("allowNonStandardGrouping", false),
            })
        },
    }
}

struct UnderscoresInNumericLiterals {
    meta: RuleMeta,
    acceptable_length: i64,
    allow_non_standard_grouping: bool,
}

impl Rule for UnderscoresInNumericLiterals {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // Boolean, character and null constants never parse as numbers.
        for kind in [INTEGER_CONSTANT, FLOAT_CONSTANT] {
            for &expr in ctx.nodes(kind) {
                if let Some(message) = self.violation(t, expr) {
                    ctx.report(expr, message);
                }
            }
        }
    }
}

impl UnderscoresInNumericLiterals {
    fn violation(&self, t: &SyntaxTree, expr: NodeId) -> Option<&'static str> {
        let normalized = normalize_for_matching(t.node_text(expr));
        if is_not_decimal_number(&normalized) || is_serial_uid_property(t, expr) {
            return None;
        }
        let number = normalized.split('.').next().unwrap_or_default();
        if !self.allow_non_standard_grouping && has_non_standard_grouping(number) {
            return Some("The number contains a non standard grouping.");
        }
        // `\d{acceptableLength + 1,}`
        if longest_digit_run(number) as i64 > self.acceptable_length {
            return Some("This number should be separated by underscores in order to increase readability.");
        }
        None
    }
}

fn normalize_for_matching(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    let s = lower.strip_suffix('l').unwrap_or(&lower);
    let s = s.strip_suffix('d').unwrap_or(s);
    let s = s.strip_suffix('f').unwrap_or(s);
    s.to_owned()
}

/// `rawText.replace("_", "").toDoubleOrNull() == null || hex || binary`. Rust's float parser
/// accepts the same decimal literal forms Kotlin numeric literals can take here.
fn is_not_decimal_number(raw: &str) -> bool {
    let digits = raw.replace('_', "");
    let parses = digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') && digits.parse::<f64>().is_ok();
    !parses || raw.starts_with("0x") || raw.starts_with("0b")
}

/// `contains('_') && !matches("""\d{1,3}(?:_\d{3})*""")`.
fn has_non_standard_grouping(s: &str) -> bool {
    if !s.contains('_') {
        return false;
    }
    let mut groups = s.split('_');
    let first_ok = groups.next().is_some_and(|g| (1..=3).contains(&g.len()) && g.bytes().all(|b| b.is_ascii_digit()));
    let standard = first_ok && groups.all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()));
    !standard
}

fn longest_digit_run(s: &str) -> usize {
    s.split(|c: char| !c.is_ascii_digit()).map(str::len).max().unwrap_or(0)
}

fn is_serial_uid_property(t: &SyntaxTree, expr: NodeId) -> bool {
    let Some(parent) = t.parent(expr) else { return false };
    let property = if t.kind(parent) == PREFIX_EXPRESSION { t.parent(parent) } else { Some(parent) };
    let Some(property) = property.filter(|p| t.kind(*p) == PROPERTY) else { return false };
    t.name(property) == Some("serialVersionUID") && is_serializable(t, property)
}

fn is_serializable(t: &SyntaxTree, property: NodeId) -> bool {
    let mut class = t.containing_class_or_object(property);
    if let Some(c) = class.filter(|c| t.is_companion(*c)) {
        class = t.containing_class_or_object(c);
    }
    class.is_some_and(|c| t.super_type_list_entries(c).iter().any(|e| t.node_text(*e) == "Serializable"))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnderscoresInNumericLiteralsSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    fn check(code: &str) -> Vec<Issue> {
        lint(super::provider(), code)
    }
    fn check_with(config: &str, code: &str) -> Vec<Issue> {
        lint_with(super::provider(), config, code)
    }

    #[test]
    fn an_int_of_1000() {
        let code = "val myInt = 1000";
        assert!(check(code).is_empty());
        assert!(!check_with("acceptableLength: 3", code).is_empty());
    }

    #[test]
    fn an_int_of_1_000_000() {
        assert!(check("val myInt = 1_000_000").is_empty());
    }

    #[test]
    fn a_const_int_of_1000000() {
        let code = "val myInt = 1000000";
        assert!(!check(code).is_empty());
        assert!(check_with("acceptableLength: 7", code).is_empty());
    }

    #[test]
    fn a_float_of_1000f() {
        let code = "val myFloat = 1000f";
        assert!(check(code).is_empty());
        assert!(!check_with("acceptableLength: 3", code).is_empty());
    }

    #[test]
    fn a_float_of_minus_1000f() {
        let code = "val myFloat = -1000f";
        assert!(check(code).is_empty());
        assert!(!check_with("acceptableLength: 3", code).is_empty());
    }

    #[test]
    fn a_float_of_minus_1_000f() {
        assert!(check("val myFloat = -1_000f").is_empty());
    }

    #[test]
    fn a_long_of_1000000l() {
        let code = "val myLong = 1000000L";
        assert!(!check(code).is_empty());
        assert!(check_with("acceptableLength: 7", code).is_empty());
    }

    #[test]
    fn double_with_decimals() {
        assert!(check("val myDouble = 1_000_000.00_000_000").is_empty());
    }

    #[test]
    fn a_function_with_default_int_parameter_value_1000() {
        let code = "fun testFunction(testParam: Int = 1000) {}";
        assert!(check(code).is_empty());
        assert!(!check_with("acceptableLength: 3", code).is_empty());
    }

    #[test]
    fn an_annotation_with_numeric_literals_0_and_10() {
        assert!(check("fun setCustomDimension(@IntRange(from = 0, to = 10) index: Int, value: String?) {}").is_empty());
    }

    #[test]
    fn an_annotation_with_numeric_literals_0_and_1000000() {
        assert!(!check("fun setCustomDimension(@IntRange(from = 0, to = 1000000) index: Int, value: String?) {}").is_empty());
    }

    #[test]
    fn an_int_of_1000_00_00() {
        let code = "val myInt = 1000_00_00";
        assert!(!check(code).is_empty());
        assert!(!check_with("acceptableLength: 99", code).is_empty());
        assert!(check_with("allowNonStandardGrouping: true", code).is_empty());
    }

    #[test]
    fn a_binary_int_of_0b1011() {
        assert!(check("val myBinInt = 0b1011").is_empty());
    }

    #[test]
    fn a_hexadecimal_int_of_0x1facdf() {
        assert!(check("val myHexInt = 0x1facdf").is_empty());
    }

    #[test]
    fn a_hexadecimal_int_of_0x_ffffff() {
        assert!(check("val myHexInt = 0xFFFFFF").is_empty());
    }

    #[test]
    fn a_property_named_serial_version_uid_in_an_object_that_implements_serializable() {
        let code = trim_indent(
            r#"
            import java.io.Serializable

            object TestSerializable : Serializable {
                private val serialVersionUID = 314159L
            }
            "#,
        );
        assert!(check(&code).is_empty());
    }

    #[test]
    fn a_long_property_named_serial_version_uid_in_an_object_that_does_not_implement_serializable() {
        let code = trim_indent(
            r#"
            object TestSerializable {
                private val serialVersionUID = 314159L
            }
            "#,
        );
        assert!(!check(&code).is_empty());
    }

    #[test]
    fn a_long_property_with_underscores_named_serial_version_uid_in_an_object_that_does_not_implement_serializable() {
        let code = trim_indent(
            r#"
            object TestSerializable {
                private val serialVersionUID = 314_159L
            }
            "#,
        );
        assert!(check(&code).is_empty());
    }

    #[test]
    fn companion_does_not_report_a_negative_serial_version_uid_number() {
        let code = trim_indent(
            r#"
            import java.io.Serializable

            class Test : Serializable {
                companion object {
                    private const val serialVersionUID = -43857148126114372L
                }
            }
            "#,
        );
        assert!(check(&code).is_empty());
    }

    #[test]
    fn companion_does_not_report_a_positive_serial_version_uid_number() {
        let code = trim_indent(
            r#"
            import java.io.Serializable

            class Test : Serializable {
                companion object {
                    private const val serialVersionUID = 43857148126114372L
                }
            }
            "#,
        );
        assert!(check(&code).is_empty());
    }

    #[test]
    fn class_does_not_report_a_negative_serial_version_uid_number() {
        let code = trim_indent(
            r#"
            import java.io.Serializable

            class Test : Serializable {
                private val serialVersionUID = -43857148126114372L
            }
            "#,
        );
        assert!(check(&code).is_empty());
    }

    #[test]
    fn class_does_not_report_a_positive_serial_version_uid_number() {
        let code = trim_indent(
            r#"
            import java.io.Serializable

            class Test : Serializable {
                private val serialVersionUID = 43857148126114372L
            }
            "#,
        );
        assert!(check(&code).is_empty());
    }

    #[test]
    fn an_int_of_10000() {
        let code = "val myInt = 10000";
        assert!(!check(code).is_empty());
        assert!(check_with("acceptableLength: 5", code).is_empty());
    }

    #[test]
    fn float_with_decimals() {
        assert!(check("val myFloat = 30_000_000.1415926535897932385f").is_empty());
    }

    #[test]
    fn pi() {
        assert!(check("val myDouble = 3.1415926535897932385").is_empty());
    }

    #[test]
    fn double() {
        assert!(!check_with("acceptableLength: 3", "val myDouble = 3000.1415926535897932385").is_empty());
    }

    #[test]
    fn float() {
        let code = "val myFloat = 1000000.31415926535f";
        assert!(!check(code).is_empty());
        assert!(check_with("acceptableLength: 7", code).is_empty());
    }

    #[test]
    fn string() {
        assert!(check(r#"val myString = "1000000.3141592""#).is_empty());
    }
}
