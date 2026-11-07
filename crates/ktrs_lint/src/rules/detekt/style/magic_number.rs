//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/MagicNumber.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use yaml_rust2::Yaml;

use super::util_part2::{is_local_property, psi_children};
use crate::rules::detekt::common::invalid_config;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const RANGE_OPERATORS: &[&str] = &["downTo", "until", "step"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MagicNumber",
            rule_set: "style",
            description: "Report magic numbers. Magic number is a numeric literal that is not defined as a constant and hence it's unclear what the purpose of this number is. It's better to declare such numbers as constants and give them a proper name. By default, -1, 0, 1, and 2 are not considered to be magic numbers.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let ignore_numbers = ignore_numbers_config(config)
                .iter()
                .map(|n| parse_as_double(n).unwrap_or_else(|| invalid_config(meta, "ignoreNumbers", format!("NumberFormatException: {n:?}"))))
                .collect();
            Box::new(MagicNumber {
                meta: meta.clone(),
                ignore_numbers,
                ignore_hash_code_function: config.bool_or("ignoreHashCodeFunction", true),
                ignore_property_declaration: config.bool_or("ignorePropertyDeclaration", true),
                ignore_local_variable_declaration: config.bool_or("ignoreLocalVariableDeclaration", true),
                ignore_constant_declaration: config.bool_or("ignoreConstantDeclaration", true),
                ignore_companion_object_property_declaration: config.bool_or("ignoreCompanionObjectPropertyDeclaration", true),
                ignore_annotation: config.bool_or("ignoreAnnotation", false),
                ignore_named_argument: config.bool_or("ignoreNamedArgument", true),
                ignore_enums: config.bool_or("ignoreEnums", false),
                ignore_ranges: config.bool_or("ignoreRanges", false),
                ignore_extension_functions: config.bool_or("ignoreExtensionFunctions", true),
            })
        },
    }
}

/// `ignoreNumbers` as strings (YAML numbers are accepted as their text).
fn ignore_numbers_config(config: &Config) -> Vec<String> {
    match config.yaml("ignoreNumbers") {
        Some(Yaml::Array(items)) => items
            .iter()
            .map(|y| match y {
                Yaml::String(s) | Yaml::Real(s) => s.clone(),
                Yaml::Integer(i) => i.to_string(),
                other => format!("{other:?}"),
            })
            .collect(),
        _ => config.str_list_or("ignoreNumbers", &["-1", "0", "1", "2"]),
    }
}

struct MagicNumber {
    meta: RuleMeta,
    ignore_numbers: Vec<f64>,
    ignore_hash_code_function: bool,
    ignore_property_declaration: bool,
    ignore_local_variable_declaration: bool,
    ignore_constant_declaration: bool,
    ignore_companion_object_property_declaration: bool,
    ignore_annotation: bool,
    ignore_named_argument: bool,
    ignore_enums: bool,
    ignore_ranges: bool,
    ignore_extension_functions: bool,
}

impl Rule for MagicNumber {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [INTEGER_CONSTANT, FLOAT_CONSTANT] {
            for &expression in ctx.nodes(kind) {
                let Some(parent) = t.parent(expression) else { continue };
                let raw_number = if has_unary_minus_prefix(t, parent) { t.node_text(parent) } else { t.node_text(expression) };
                // `List<Double>.contains` uses `Double.equals` (bitwise: -0.0 != 0.0, NaN == NaN).
                let Some(number) = parse_as_double(raw_number) else { continue };
                if self.ignore_numbers.iter().any(|n| n.to_bits() == number.to_bits()) {
                    continue;
                }
                if self.is_ignored_by_config(t, expression, parent)
                    || is_part_of_function_return_constant(t, parent)
                    || is_part_of_constructor_or_function_constant(t, parent)
                {
                    continue;
                }
                ctx.report(expression, "This expression contains a magic number. Consider defining it to a well named constant.");
            }
        }
    }
}

/// The closest enclosing elements of the kinds MagicNumber looks at (`getNonStrictParentOfType`).
#[derive(Default)]
struct Enclosing {
    property: Option<NodeId>,
    object: Option<NodeId>,
    function: Option<NodeId>,
    value_argument: Option<NodeId>,
    annotation_entry: bool,
    enum_entry: bool,
    call_element: bool,
}

impl Enclosing {
    fn of(t: &SyntaxTree, expression: NodeId) -> Enclosing {
        let mut e = Enclosing::default();
        for a in t.ancestors(expression) {
            match t.kind(a) {
                PROPERTY => {
                    e.property.get_or_insert(a);
                }
                OBJECT_DECLARATION => {
                    e.object.get_or_insert(a);
                }
                FUN => {
                    e.function.get_or_insert(a);
                }
                VALUE_ARGUMENT => {
                    e.value_argument.get_or_insert(a);
                }
                ANNOTATION_ENTRY => {
                    e.annotation_entry = true;
                    // `KtAnnotationEntry` is also a `KtCallElement`.
                    e.call_element = true;
                }
                ENUM_ENTRY => e.enum_entry = true,
                CALL_EXPRESSION | SUPER_TYPE_CALL_ENTRY | CONSTRUCTOR_DELEGATION_CALL => e.call_element = true,
                _ => {}
            }
        }
        e
    }
}

impl MagicNumber {
    fn is_ignored_by_config(&self, t: &SyntaxTree, expression: NodeId, parent: NodeId) -> bool {
        let e = Enclosing::of(t, expression);
        let is_property = e.property.is_some_and(|p| !is_local_property(t, p));
        let is_local_property = e.property.is_some_and(|p| is_local_property(t, p));
        let is_constant_property = is_property && e.property.is_some_and(|p| t.has_modifier(p, CONST_KEYWORD));
        let is_companion_object_property = is_property && e.object.is_some_and(|o| t.is_companion(o));
        let is_named_argument =
            e.value_argument.is_some_and(|a| t.first_child_of_kind(a, VALUE_ARGUMENT_NAME).is_some()) && e.call_element;
        (self.ignore_property_declaration && is_property)
            || (self.ignore_local_variable_declaration && is_local_property)
            || (self.ignore_constant_declaration && is_constant_property)
            || (self.ignore_companion_object_property_declaration && is_companion_object_property)
            || (self.ignore_annotation && e.annotation_entry)
            || (self.ignore_hash_code_function && e.function.is_some_and(|f| t.is_hash_code_function(f)))
            || (self.ignore_enums && e.enum_entry)
            || (self.ignore_named_argument && is_named_argument)
            || (self.ignore_ranges && is_part_of_range(t, parent))
            || (self.ignore_extension_functions && t.kind(parent) == DOT_QUALIFIED_EXPRESSION)
    }
}

fn has_unary_minus_prefix(t: &SyntaxTree, element: NodeId) -> bool {
    t.kind(element) == PREFIX_EXPRESSION && is_minus_operation_reference(t, t.first_child(element))
}

fn is_minus_operation_reference(t: &SyntaxTree, element: Option<NodeId>) -> bool {
    element.is_some_and(|op| t.kind(op) == OPERATION_REFERENCE && t.first_child(op).is_some_and(|c| t.kind(c) == MINUS))
}

/// `parent is KtNamedFunction || (parent is KtReturnExpression && parent.parent.children.size == 1)`.
fn is_part_of_function_return_constant(t: &SyntaxTree, parent: NodeId) -> bool {
    match t.kind(parent) {
        FUN => true,
        RETURN => t.parent(parent).is_some_and(|gp| psi_children(t, gp).count() == 1),
        _ => false,
    }
}

fn is_part_of_constructor_or_function_constant(t: &SyntaxTree, parent: NodeId) -> bool {
    t.kind(parent) == VALUE_PARAMETER
        && t.parent(parent)
            .and_then(|l| t.parent(l))
            .is_some_and(|owner| matches!(t.kind(owner), FUN | PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR))
}

fn is_range_binary(t: &SyntaxTree, binary: NodeId) -> bool {
    t.operation_token(binary) == Some(RANGE)
        || t.operation_reference(binary).is_some_and(|op| RANGE_OPERATORS.contains(&t.node_text(op)))
}

fn is_part_of_range(t: &SyntaxTree, parent: NodeId) -> bool {
    match t.kind(parent) {
        BINARY_EXPRESSION => is_range_binary(t, parent),
        PREFIX_EXPRESSION => {
            is_minus_operation_reference(t, t.first_child(parent))
                && t.parent(parent).is_some_and(|gp| t.kind(gp) == BINARY_EXPRESSION && is_range_binary(t, gp))
        }
        _ => false,
    }
}

/// detekt `parseAsDouble`, `None` where Kotlin throws `NumberFormatException`.
fn parse_as_double(raw_number: &str) -> Option<f64> {
    let normalized = normalize_for_parsing_as_double(raw_number);
    if let Some(hex) = normalized.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok().map(|v| v as f64)
    } else if let Some(bin) = normalized.strip_prefix("0b") {
        i64::from_str_radix(bin, 2).ok().map(|v| v as f64)
    } else {
        java_parse_double(&normalized)
    }
}

fn normalize_for_parsing_as_double(text: &str) -> String {
    let mut s: String = text.trim().to_lowercase().replace('_', "");
    for suffix in ["ul", "l", "d", "f", "u"] {
        if s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
        }
    }
    s
}

/// `java.lang.Double.parseDouble` for decimal input (the lowercase, suffix-free text produced by
/// [normalize_for_parsing_as_double]). Rust's parser additionally accepts `inf`/`nan` spellings,
/// which Java rejects in lowercase.
fn java_parse_double(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'+' | b'-')) {
        return None;
    }
    s.parse::<f64>().ok()
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/MagicNumberSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, starts, trim_indent};

    const IGNORE_NUMBERS_EMPTY: &str = "ignoreNumbers: []";
    const NO_PROPS: &str = "ignorePropertyDeclaration: false";

    fn run(config: &str, code: &str) -> Vec<(u32, u32)> {
        starts(&lint_with(super::provider(), config, &trim_indent(code)))
    }

    fn count(config: &str, code: &str) -> usize {
        run(config, code).len()
    }

    fn empty_and_no_props() -> String {
        format!("{IGNORE_NUMBERS_EMPTY}\n{NO_PROPS}")
    }

    #[test]
    fn a_float_of_1() {
        let code = "val myFloat = 1.0f";
        assert_eq!(count("", code), 0);
        assert_eq!(run(&empty_and_no_props(), code), vec![(1, 15)]);
    }

    #[test]
    fn a_const_float_of_1() {
        let code = "const val MY_FLOAT = 1.0f";
        assert_eq!(count("", code), 0);
        assert_eq!(count(IGNORE_NUMBERS_EMPTY, code), 0);
    }

    #[test]
    fn an_integer_of_1() {
        let code = "val myInt = 1";
        assert_eq!(count("", code), 0);
        assert_eq!(run(&empty_and_no_props(), code), vec![(1, 13)]);
    }

    #[test]
    fn a_const_integer_of_1() {
        let code = "const val MY_INT = 1";
        assert_eq!(count("", code), 0);
        assert_eq!(count(IGNORE_NUMBERS_EMPTY, code), 0);
    }

    #[test]
    fn a_long_of_1() {
        let code = "val myLong = 1L";
        assert_eq!(count("", code), 0);
        assert_eq!(run(&empty_and_no_props(), code), vec![(1, 14)]);
    }

    #[test]
    fn a_long_of_minus_1() {
        let code = "val myLong = -1L";
        assert_eq!(count("", code), 0);
        assert_eq!(run(&empty_and_no_props(), code), vec![(1, 15)]);
    }

    #[test]
    fn a_long_of_minus_2() {
        let code = "val myLong = -2L";
        assert_eq!(count("", code), 0);
        assert_eq!(run(NO_PROPS, code), vec![(1, 15)]);
        assert_eq!(count("ignoreNumbers: ['-2L']", code), 0);
        assert_eq!(count("ignoreNumbers: ['-2f']", code), 0);
        assert_eq!(run(&format!("ignoreNumbers: ['1', '2', '3', '-1', '0']\n{NO_PROPS}"), code), vec![(1, 15)]);
    }

    #[test]
    fn a_const_long_of_1() {
        let code = "const val MY_LONG = 1L";
        assert_eq!(count("", code), 0);
        assert_eq!(count(IGNORE_NUMBERS_EMPTY, code), 0);
    }

    #[test]
    fn a_double_of_1() {
        let code = "val myDouble = 1.0";
        assert_eq!(count("", code), 0);
        assert_eq!(run(&empty_and_no_props(), code), vec![(1, 16)]);
    }

    #[test]
    fn a_const_double_of_1() {
        let code = "const val MY_DOUBLE = 1.0";
        assert_eq!(count("", code), 0);
        assert_eq!(count(IGNORE_NUMBERS_EMPTY, code), 0);
    }

    #[test]
    fn a_hex_of_1() {
        let code = "val myHex = 0x1";
        assert_eq!(count("", code), 0);
        assert_eq!(run(&empty_and_no_props(), code), vec![(1, 13)]);
    }

    #[test]
    fn a_const_hex_of_1() {
        let code = "const val MY_HEX = 0x1";
        assert_eq!(count("", code), 0);
        assert_eq!(count(IGNORE_NUMBERS_EMPTY, code), 0);
    }

    #[test]
    fn an_integer_of_300() {
        let code = "val myInt = 300";
        assert_eq!(count("ignoreNumbers: ['300']", code), 0);
        assert_eq!(count("ignoreNumbers: ['300.0']", code), 0);
    }

    #[test]
    fn a_binary_literal() {
        let code = "val myBinary = 0b01001";
        assert_eq!(count(NO_PROPS, code), 1);
        assert_eq!(count("ignoreNumbers: ['0b01001']", code), 0);
    }

    #[test]
    fn an_integer_literal_with_underscores() {
        let code = "val myInt = 100_000";
        assert_eq!(count("", code), 0);
        assert_eq!(run(NO_PROPS, code), vec![(1, 13)]);
        assert_eq!(count("ignoreNumbers: ['100_000']", code), 0);
        assert_eq!(count("ignoreNumbers: ['10_00_00']", code), 0);
        assert_eq!(count("ignoreNumbers: ['100000']", code), 0);
    }

    #[test]
    fn an_if_statement_with_magic_numbers() {
        assert_eq!(run(NO_PROPS, "val myInt = if (5 < 6) 7 else 8"), vec![(1, 17), (1, 21), (1, 24), (1, 31)]);
    }

    #[test]
    fn a_when_statement_with_magic_numbers() {
        let code = r#"
            fun test(x: Int): Int {
                when (x) {
                    5 -> return 5
                    4 -> return 4
                    3 -> return 3
                }
            }
        "#;
        assert_eq!(run("", code), vec![(3, 9), (3, 21), (4, 9), (4, 21), (5, 9), (5, 21)]);
    }

    #[test]
    fn a_method_containing_variables_with_magic_numbers() {
        let code = r#"
            fun test(x: Int) {
                val i = 5
            }
        "#;
        assert_eq!(count("", code), 0);
        assert_eq!(count("ignoreLocalVariableDeclaration: false", code), 1);
    }

    #[test]
    fn a_boolean_value() {
        let code = r#"
            fun test() : Boolean {
                return true;
            }
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn a_non_numeric_constant_expression() {
        assert_eq!(count("", "val surprise = true"), 0);
    }

    #[test]
    fn a_float_of_0_5() {
        let code = "val test = 0.5f";
        assert_eq!(count("", code), 0);
        assert_eq!(run(NO_PROPS, code), vec![(1, 12)]);
        assert_eq!(count("ignoreNumbers: ['.5']", code), 0);
    }

    #[test]
    fn a_magic_number_number_in_a_constructor_call() {
        assert_eq!(count(NO_PROPS, "val file = Array<String?>(42) { null }"), 1);
    }

    #[test]
    #[should_panic(expected = "NumberFormatException")]
    fn an_invalid_ignored_number_throws_a_number_format_exception() {
        count(&format!("ignoreNumbers: ['banana']\n{NO_PROPS}"), "val i = 0");
    }

    #[test]
    fn an_empty_ignored_number_does_not_throw_an_exception() {
        count(IGNORE_NUMBERS_EMPTY, "");
    }

    const IGNORING_PROPERTIES: &str = r#"
        @Magic(number = 69)
        class A {
            val boringNumber = 42
            const val BORING_CONSTANT = 93871
            val duration = Duration.seconds(10)
            val durationWithStdlibFunction = 10.toDuration(DurationUnit.MILLISECONDS)

            override fun hashCode(): Int {
                val iAmSoMagic = 7328672
            }

            companion object {
                val anotherBoringNumber = 43
                const val anotherBoringConstant = 93872
                val color = Color(0x66000000)
                val colorWithExplicitParameter = Color(color = 0x66000000)
            }
        }

        data class Color(val color: Int)
    "#;

    #[test]
    fn ignoring_properties_should_report_all_without_ignore_flags() {
        let config = "ignorePropertyDeclaration: false\nignoreLocalVariableDeclaration: false\nignoreAnnotation: false\nignoreNamedArgument: false\nignoreHashCodeFunction: false\nignoreConstantDeclaration: false\nignoreCompanionObjectPropertyDeclaration: false";
        assert_eq!(
            run(config, IGNORING_PROPERTIES),
            vec![(1, 17), (3, 24), (4, 33), (5, 37), (9, 26), (13, 35), (14, 43), (15, 27), (16, 56)]
        );
    }

    #[test]
    fn ignoring_properties_should_not_report_any_issues_with_all_ignore_flags() {
        let config = "ignorePropertyDeclaration: true\nignoreAnnotation: true\nignoreHashCodeFunction: true\nignoreConstantDeclaration: true\nignoreCompanionObjectPropertyDeclaration: true";
        assert_eq!(count(config, IGNORING_PROPERTIES), 0);
    }

    const COMPANION: &str = r#"
        class A {

            companion object {
                val anotherBoringNumber = 43
                const val anotherBoringConstant = 93872
            }
        }
    "#;

    fn companion_config(property: bool, constant: bool, companion: &str) -> String {
        format!(
            "ignorePropertyDeclaration: {property}\nignoreConstantDeclaration: {constant}\nignoreCompanionObjectPropertyDeclaration: {companion}"
        )
    }

    #[test]
    fn companion_object_should_not_report_any_issues_by_default() {
        assert_eq!(count("", COMPANION), 0);
    }

    #[test]
    fn companion_object_ignoring_properties_but_not_constants_nor_companion_objects() {
        assert_eq!(count(&companion_config(true, false, "false"), COMPANION), 0);
    }

    #[test]
    fn companion_object_ignoring_properties_and_constants_but_not_companion_objects() {
        assert_eq!(count(&companion_config(true, true, "false"), COMPANION), 0);
    }

    #[test]
    fn companion_object_ignoring_properties_constants_and_companion_objects() {
        assert_eq!(count(&companion_config(true, true, "'true'"), COMPANION), 0);
    }

    #[test]
    fn companion_object_ignoring_companion_objects_but_not_properties_and_constants() {
        assert_eq!(count(&companion_config(false, false, "true"), COMPANION), 0);
    }

    #[test]
    fn companion_object_should_report_property_when_ignoring_constants_but_not_properties_and_companion_objects() {
        assert_eq!(run(&companion_config(false, true, "false"), COMPANION), vec![(4, 35)]);
    }

    #[test]
    fn companion_object_should_report_property_and_constant_when_not_ignoring_properties_constants_nor_companion_objects() {
        assert_eq!(run(&companion_config(false, false, "false"), COMPANION), vec![(4, 35), (5, 43)]);
    }

    #[test]
    fn a_property_without_number_should_not_lead_to_a_crash_276() {
        assert_eq!(count("", "private var pair: Pair<String, Int>? = null"), 0);
    }

    fn constructor_invocation(number: &str) -> String {
        format!(
            "data class Model(\n        val someVal: Int,\n        val other: String = \"default\"\n)\n\nvar model = Model(someVal = {number})"
        )
    }

    const NAMED_OFF: &str = "ignoreNamedArgument: false\nignorePropertyDeclaration: false";

    #[test]
    fn constructor_invocation_should_not_ignore_int() {
        assert_eq!(count(NAMED_OFF, &constructor_invocation("53")), 1);
    }

    #[test]
    fn constructor_invocation_should_not_ignore_float() {
        assert_eq!(count(NAMED_OFF, &constructor_invocation("53f")), 1);
    }

    #[test]
    fn constructor_invocation_should_not_ignore_binary() {
        assert_eq!(count(NAMED_OFF, &constructor_invocation("0b01001")), 1);
    }

    #[test]
    fn constructor_invocation_should_ignore_integer_with_underscores() {
        assert_eq!(count(NAMED_OFF, &constructor_invocation("101_000")), 1);
    }

    #[test]
    fn constructor_invocation_should_ignore_numbers_by_default() {
        assert_eq!(count("", &constructor_invocation("53")), 0);
    }

    #[test]
    fn constructor_invocation_should_ignore_negative_numbers_by_default() {
        assert_eq!(count("", &constructor_invocation("-53")), 0);
    }

    #[test]
    fn should_ignore_named_arguments_in_inheritance_992() {
        let code = r#"
            abstract class A(n: Int)

            object B : A(n = 5)
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn should_ignore_named_arguments_in_parameter_annotations_1115() {
        let code = "@JvmStatic fun setCustomDimension(@IntRange(from = 0, to = 19) index: Int, value: String?) {}";
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn issue_659_should_detect_the_argument_by_default() {
        let code = "data class Model(\n        val someVal: Int,\n        val other: String = \"default\"\n)\n\nvar model = Model(53)";
        assert_eq!(count(NO_PROPS, code), 1);
    }

    fn function_invocation(number: &str) -> String {
        format!("fun tested(someVal: Int, other: String = \"default\") {{}}\n\nval t = tested(someVal = {number})")
    }

    #[test]
    fn function_invocation_should_ignore_int_by_default() {
        assert_eq!(count("", &function_invocation("53")), 0);
    }

    #[test]
    fn function_invocation_should_ignore_float_by_default() {
        // Kotlin interpolates `53f` as `53.0`.
        assert_eq!(count("", &function_invocation("53.0")), 0);
    }

    #[test]
    fn function_invocation_should_ignore_binary_by_default() {
        // Kotlin interpolates `0b01001` as `9`.
        assert_eq!(count("", &function_invocation("9")), 0);
    }

    #[test]
    fn function_invocation_should_ignore_integer_with_underscores() {
        assert_eq!(count("", &function_invocation("101000")), 0);
    }

    const ENUM_ARGUMENT: &str = r#"
        enum class Bag(id: Int) {
            SMALL(1),
            EXTRA_LARGE(5)
        }
    "#;

    #[test]
    fn enum_constructor_argument_should_be_reported_by_default() {
        assert_eq!(count("", ENUM_ARGUMENT), 1);
    }

    #[test]
    fn enum_constructor_argument_numbers_when_ignore_enums_is_set_to_true() {
        assert_eq!(count("ignoreEnums: true", ENUM_ARGUMENT), 0);
    }

    const ENUM_NAMED_ARGUMENT: &str = r#"
        enum class Bag(id: Int) {
            SMALL(id = 1),
            EXTRA_LARGE(id = 5)
        }
    "#;

    #[test]
    fn enum_constructor_as_named_argument_should_be_reported() {
        assert_eq!(count("ignoreNamedArgument: false", ENUM_NAMED_ARGUMENT), 1);
    }

    #[test]
    fn enum_constructor_as_named_argument_numbers_when_ignore_enums_is_set_to_true() {
        assert_eq!(count("ignoreNamedArgument: false\nignoreEnums: true", ENUM_NAMED_ARGUMENT), 0);
    }

    #[test]
    fn in_constructor_invocation_with_complex_expression() {
        let code = r#"
            data class Image(val size: Float)
            val a = Image(
              size = if (true) 1f else 0.6f
            )
        "#;
        assert_eq!(count("ignoreNamedArgument: true", code), 0);
    }

    #[test]
    fn does_not_report_functions_that_always_returns_a_constant_value() {
        let code = r#"
            fun x() = 9
            fun y(): Int { return 9 }
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn reports_functions_that_does_not_return_a_constant_value() {
        let code = r#"
            fun x() = 9 + 1
            fun y(): Int { return 9 + 1 }
        "#;
        assert_eq!(count("", code), 2);
    }

    #[test]
    fn in_class_declaration_with_default_parameters_reports_no_finding() {
        assert_eq!(count("", "class SomeClassWithDefault(val defaultValue: Int = 10)"), 0);
    }

    #[test]
    fn in_class_declaration_with_default_parameters_reports_no_finding_for_an_explicit_declaration() {
        assert_eq!(count("", "class SomeClassWithDefault constructor(val defaultValue: Int = 10)"), 0);
    }

    #[test]
    fn in_class_declaration_with_default_parameters_reports_no_finding_for_a_function_expression() {
        let code = r#"
            import java.time.Duration

            class SomeClassWithDefault constructor(val defaultValue: Duration = 10.toDuration(DurationUnit.MILLISECONDS))
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn default_parameters_in_secondary_constructor_reports_no_finding() {
        let code = r#"
            class SomeClassWithDefault {
                constructor(defaultValue: Int = 10) { }
            }
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn default_parameters_in_secondary_constructor_reports_no_finding_for_a_function_expression() {
        let code = r#"
            class SomeClassWithDefault {
                constructor(defaultValue: Duration = 10.toDuration(DurationUnit.MILLISECONDS)) { }
            }
        "#;
        assert_eq!(count("", code), 0);
    }

    #[test]
    fn default_parameters_in_function_reports_no_finding() {
        assert_eq!(count("", "fun f(p: Int = 100) {}"), 0);
    }

    #[test]
    fn default_parameters_in_function_reports_no_finding_for_a_function_expression() {
        assert_eq!(count("", "fun f(p: Duration = 10.toDuration(DurationUnit.MILLISECONDS)) {}"), 0);
    }

    const RANGE_CASES: &[&str] = &[
        "val range = 1..27",
        "val range = -1..-27",
        "val range = (1..27)",
        "val range = 27 downTo 1",
        "val range = 1 until 27 step 1",
        "val range = -1 until -27 step 1",
        "val inRange = 1 in 1..27",
        "val inRange = (1 in 27 downTo 0 step 1)",
        "val inRange = (1..27 step 1).last",
    ];

    #[test]
    fn range_does_not_report_a_finding_by_default() {
        for code in RANGE_CASES {
            assert_eq!(count("", code), 0, "{code}");
        }
    }

    #[test]
    fn range_reports_a_finding_when_ignore_property_declaration_is_off() {
        for code in RANGE_CASES {
            assert_eq!(count(NO_PROPS, code), 1, "{code}");
        }
    }

    #[test]
    fn range_reports_a_finding_if_ranges_are_not_ignored() {
        for code in RANGE_CASES {
            assert_eq!(count("ignoreRanges: false\nignorePropertyDeclaration: false", code), 1, "{code}");
        }
    }

    #[test]
    fn range_reports_no_finding_if_ranges_are_ignored() {
        for code in RANGE_CASES {
            assert_eq!(count("ignoreRanges: true", code), 0, "{code}");
        }
    }

    #[test]
    fn reports_a_finding_for_a_parenthesized_number_if_ranges_are_ignored() {
        assert_eq!(count("ignoreRanges: true\nignorePropertyDeclaration: false", "val foo : Int = (127)"), 1);
    }

    #[test]
    fn reports_a_finding_for_an_addition_if_ranges_are_ignored() {
        assert_eq!(count("ignoreRanges: true\nignorePropertyDeclaration: false", "val foo : Int = 1 + 27"), 1);
    }

    #[test]
    fn a_number_assigned_to_a_local_variable() {
        let code = "fun f() { val a = 3; }";
        assert_eq!(count("", code), 0);
        assert_eq!(count("ignoreLocalVariableDeclaration: false", code), 1);
        assert_eq!(count("ignoreLocalVariableDeclaration: true", code), 0);
    }

    const MEANINGFUL: &str = "ignoreLocalVariableDeclaration: true\nignoreNamedArgument: true";

    #[test]
    fn meaningful_variables_should_report_3() {
        assert_eq!(count(MEANINGFUL, "fun bar() { foo(3) }; fun foo(n: Int) {}"), 1);
    }

    #[test]
    fn meaningful_variables_should_not_report_named_3() {
        assert_eq!(count(MEANINGFUL, "fun bar() { foo(param=3) }; fun foo(param: Int) {}"), 0);
    }

    #[test]
    fn meaningful_variables_should_not_report_3_due_to_scoped_describing_variable() {
        assert_eq!(count(MEANINGFUL, "fun bar() { val a = 3; foo(a) }; fun foo(n: Int) {}"), 0);
    }

    const EXTENSIONS: &str = "ignoreExtensionFunctions: true\nignorePropertyDeclaration: false";

    #[test]
    fn extension_function_should_not_report_when_function() {
        let code = r#"
            fun Int.dp() = this + 1

            val a = 500.dp()
        "#;
        assert_eq!(count(EXTENSIONS, code), 0);
    }

    #[test]
    fn extension_function_should_not_report_when_property() {
        let code = r#"
            val Int.dp: Int
              get() = this + 1

            val a = 500.dp
        "#;
        assert_eq!(count(EXTENSIONS, code), 0);
    }

    #[test]
    fn extension_function_should_report_the_argument() {
        let code = r#"
            fun Int.dp(a: Int) = this + a

            val a = 500.dp(400)
        "#;
        assert_eq!(count(EXTENSIONS, code), 1);
    }

    #[test]
    fn should_report_unsigned_integer_literal() {
        assert_eq!(run(NO_PROPS, "val myUInt = 65520U"), vec![(1, 14)]);
    }

    #[test]
    fn should_not_report_unsigned_integer_literal_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['65520U']", "val myUInt = 65520U"), 0);
    }

    #[test]
    fn should_report_unsigned_long_literal() {
        assert_eq!(run(NO_PROPS, "val myULong = 65520UL"), vec![(1, 15)]);
    }

    #[test]
    fn should_not_report_unsigned_long_literal_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['65520UL']", "val myULong = 65520UL"), 0);
    }

    #[test]
    fn should_report_unsigned_hex_literal() {
        assert_eq!(run(NO_PROPS, "val myUHex = 0xFFF0U"), vec![(1, 14)]);
    }

    #[test]
    fn should_not_report_unsigned_hex_literal_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['0xFFF0U']", "val myUHex = 0xFFF0U"), 0);
    }

    #[test]
    fn should_report_unsigned_hex_long_literal() {
        assert_eq!(run(NO_PROPS, "val myUHexLong = 0xFFF0UL"), vec![(1, 18)]);
    }

    #[test]
    fn should_report_unsigned_literals_in_function_calls() {
        let code = r#"
            fun someFunction(x: UInt) {}
            fun test() { someFunction(65520U) }
        "#;
        assert_eq!(run("", code), vec![(2, 27)]);
    }

    #[test]
    fn should_report_unsigned_literals_in_array_initialization() {
        assert_eq!(run(NO_PROPS, "val array = arrayOf(1U, 2U, 65520U)"), vec![(1, 29)]);
    }

    #[test]
    fn should_not_report_unsigned_literals_in_property_declarations_by_default() {
        assert_eq!(count("", "val myUInt = 65520U"), 0);
    }

    #[test]
    fn should_not_report_unsigned_literals_in_property_declarations_when_ignored() {
        assert_eq!(count("ignorePropertyDeclaration: true", "val myUInt = 65520U"), 0);
    }

    #[test]
    fn should_report_multiple_unsigned_literals() {
        let code = r#"
            val a = 65520U
            val b = 0xFFF0UL
            val c = 12345U
        "#;
        assert_eq!(run(NO_PROPS, code), vec![(1, 9), (2, 9), (3, 9)]);
    }

    #[test]
    fn should_report_unsigned_integer_literal_with_lowercase_u() {
        assert_eq!(run(NO_PROPS, "val myUInt = 65520u"), vec![(1, 14)]);
    }

    #[test]
    fn should_not_report_unsigned_integer_literal_with_lowercase_u_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['65520u']", "val myUInt = 65520u"), 0);
    }

    #[test]
    fn should_report_unsigned_long_literal_with_lowercase_ul() {
        assert_eq!(run(NO_PROPS, "val myULong = 65520uL"), vec![(1, 15)]);
    }

    #[test]
    fn should_not_report_unsigned_long_literal_with_lowercase_ul_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['65520uL']", "val myULong = 65520uL"), 0);
    }

    #[test]
    fn should_report_unsigned_hex_literal_with_lowercase_u() {
        assert_eq!(run(NO_PROPS, "val myUHex = 0xFFF0u"), vec![(1, 14)]);
    }

    #[test]
    fn should_not_report_unsigned_hex_literal_with_lowercase_u_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['0xFFF0u']", "val myUHex = 0xFFF0u"), 0);
    }

    #[test]
    fn should_report_unsigned_hex_long_literal_with_lowercase_ul() {
        assert_eq!(run(NO_PROPS, "val myUHexLong = 0xFFF0uL"), vec![(1, 18)]);
    }

    #[test]
    fn should_not_report_unsigned_hex_long_literal_with_lowercase_ul_when_ignored() {
        assert_eq!(count("ignoreNumbers: ['0xFFF0uL']", "val myUHexLong = 0xFFF0uL"), 0);
    }

    #[test]
    fn should_report_lowercase_unsigned_literals_in_function_calls() {
        let code = r#"
            fun someFunction(x: UInt) {}
            fun test() { someFunction(65520u) }
        "#;
        assert_eq!(run("", code), vec![(2, 27)]);
    }

    #[test]
    fn should_report_lowercase_unsigned_literals_in_array_initialization() {
        assert_eq!(run(NO_PROPS, "val array = arrayOf(1u, 2u, 65520u)"), vec![(1, 29)]);
    }

    #[test]
    fn should_report_mixed_case_unsigned_literals() {
        let code = r#"
            val a = 65520u
            val b = 0xFFF0uL
            val c = 12345U
            val d = 0xABCDUL
        "#;
        assert_eq!(run(NO_PROPS, code), vec![(1, 9), (2, 9), (3, 9), (4, 9)]);
    }

    #[test]
    fn should_handle_binary_literals_with_lowercase_unsigned_suffixes() {
        let code = r#"
            val binary1 = 0b1010u
            val binary2 = 0b1111uL
        "#;
        assert_eq!(run(NO_PROPS, code), vec![(1, 15), (2, 15)]);
    }

    #[test]
    fn should_not_report_lowercase_unsigned_literals_when_ignoring_property_declarations() {
        let code = r#"
            val myUInt = 65520u
            val myULong = 0xFFF0uL
        "#;
        assert_eq!(count("ignorePropertyDeclaration: true", code), 0);
    }

    #[test]
    fn number_parsing_matches_kotlin() {
        use super::parse_as_double;
        assert_eq!(parse_as_double("0x1F"), Some(1.0)); // `removeSuffix("f")` strips the hex digit
        assert_eq!(parse_as_double("-0x10"), None); // Java's parseDouble rejects hex without exponent
        assert_eq!(parse_as_double("1_000L"), Some(1000.0));
        assert_eq!(parse_as_double("1e3"), Some(1000.0));
        assert_eq!(parse_as_double("nan"), None);
        assert_eq!(parse_as_double("-0").map(f64::to_bits), Some((-0.0f64).to_bits()));
    }
}
