//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/PropertyNamingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `constantNamingStyle` property from detekt-rules-ktlint-wrapper
//! PropertyName.kt (detekt contributors; Apache License 2.0).

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use regex::Regex;

use super::class_name::{
    is_token_keyword_between_backticks, regex_ignoring_diacritics_and_strokes_on_letters,
};
use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PropertyName",
            rule_set: RULE_SET,
            description: "Reports incorrect property name.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(PropertyName {
                meta: meta.clone(),
                constant_naming: ConstantNamingStyle::parse(
                    &config.str_or("constantNamingStyle", "screaming_snake_case"),
                ),
            })
        },
    }
}

/// `PropertyNamingRule.ConstantNamingStyle` (`ktlint_property_naming_constant_naming`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConstantNamingStyle {
    ScreamingSnakeCase,
    PascalCase,
}

impl ConstantNamingStyle {
    /// `LowerCasingPropertyType` + `SafeEnumValueParser`; an invalid value yields the property
    /// default `screaming_snake_case`.
    fn parse(s: &str) -> ConstantNamingStyle {
        match s.to_ascii_lowercase().as_str() {
            "pascal_case" => ConstantNamingStyle::PascalCase,
            _ => ConstantNamingStyle::ScreamingSnakeCase,
        }
    }

    /// `regEx` (`\d` spelled `0-9`, see `regex_ignoring_diacritics_and_strokes_on_letters`).
    fn regex(self) -> &'static Regex {
        static SCREAMING_SNAKE_CASE: LazyLock<Regex> =
            LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("[A-Z][_A-Z0-9]*"));
        static PASCAL_CASE: LazyLock<Regex> =
            LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("[A-Z][a-zA-Z0-9]*"));
        match self {
            ConstantNamingStyle::ScreamingSnakeCase => &SCREAMING_SNAKE_CASE,
            ConstantNamingStyle::PascalCase => &PASCAL_CASE,
        }
    }

    /// `"Property name should use the ${name.replace("_", " ")} notation ..."`.
    fn violation(self) -> &'static str {
        match self {
            ConstantNamingStyle::ScreamingSnakeCase => {
                "Property name should use the screaming snake case notation when the value can not be changed"
            }
            ConstantNamingStyle::PascalCase => {
                "Property name should use the pascal case notation when the value can not be changed"
            }
        }
    }
}

static LOWER_CAMEL_CASE_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("[a-z][a-zA-Z0-9]*"));

const SERIAL_VERSION_UID_PROPERTY_NAME: &str = "serialVersionUID";

struct PropertyName {
    meta: RuleMeta,
    constant_naming: ConstantNamingStyle,
}

impl Rule for PropertyName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            let Some(identifier) = tree.find_child(property, IDENTIFIER) else {
                continue;
            };
            let text = tree.node_text(identifier);
            if is_token_keyword_between_backticks(text) {
                continue;
            }
            if tree.has_modifier(property, CONST_KEYWORD) {
                // Allow `private const val serialVersionUID: Long = 123` in objects.
                if text != SERIAL_VERSION_UID_PROPERTY_NAME
                    && !self.constant_naming.regex().is_match(text)
                {
                    emit(
                        ctx,
                        property,
                        tree.start(identifier),
                        self.constant_naming.violation(),
                    );
                }
            } else if has_custom_getter(tree, property)
                || is_top_level_value(tree, property)
                || is_object_value(tree, property)
            {
                // Can not reliably determine whether the value is immutable or not
            } else if !LOWER_CAMEL_CASE_REGEXP.is_match(text) && !text.starts_with('_') {
                // Backing properties (starting with `_`) are ignored.
                emit(
                    ctx,
                    property,
                    tree.start(identifier),
                    "Property name should start with a lowercase letter and use camel case",
                );
            }
        }
    }
}

/// `findChildByType(PROPERTY_ACCESSOR)?.findChildByType(GET_KEYWORD) != null` (first accessor only).
fn has_custom_getter(tree: &SyntaxTree, property: NodeId) -> bool {
    tree.find_child(property, PROPERTY_ACCESSOR)
        .is_some_and(|a| tree.find_child(a, GET_KEYWORD).is_some())
}

fn contains_val_keyword(tree: &SyntaxTree, property: NodeId) -> bool {
    tree.find_child(property, VAL_KEYWORD).is_some()
}

fn is_top_level_value(tree: &SyntaxTree, property: NodeId) -> bool {
    tree.parent(property)
        .is_some_and(|p| tree.kind(p) == KT_FILE)
        && contains_val_keyword(tree, property)
}

fn is_object_value(tree: &SyntaxTree, property: NodeId) -> bool {
    let Some(parent) = tree.parent(property) else {
        return false;
    };
    tree.kind(parent) == CLASS_BODY
        && tree
            .parent(parent)
            .is_some_and(|gp| tree.kind(gp) == OBJECT_DECLARATION)
        && contains_val_keyword(tree, property)
        && !tree.has_modifier(property, OVERRIDE_KEYWORD)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/PropertyNamingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::class_name::KEYWORDS;
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "PropertyName";

    /// Given an valid property name then do not emit
    #[test]
    fn given_an_valid_property_name_then_do_not_emit() {
        {
            // propertyName = 'foo'
            let code = r#"var foo = "foo""#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // propertyName = 'føø'
            let code = r#"var føø = "foo""#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // propertyName = '_foo'
            let code = r#"var _foo = "foo""#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // propertyName = '_føø'
            let code = r#"var _føø = "foo""#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given an invalid property name then do emit
    #[test]
    fn given_an_invalid_property_name_then_do_emit() {
        {
            // propertyName = 'Foo'
            let code = r#"var Foo = "foo""#;
            let t = lint(ID, code);
            t.assert_violations(&[(
                1,
                5,
                "Property name should start with a lowercase letter and use camel case",
            )]);
        }
        {
            // propertyName = 'foo_bar'
            let code = r#"var foo_bar = "foo""#;
            let t = lint(ID, code);
            t.assert_violations(&[(
                1,
                5,
                "Property name should start with a lowercase letter and use camel case",
            )]);
        }
    }

    /// Given the default constant naming style, and a const property name not in screaming case notation then do emit
    #[test]
    fn given_the_default_constant_naming_style_and_a_const_property_name_not_in_screaming_case_no()
    {
        let code = r#"const val foo = "foo"
const val FOO = "foo"
const val FOO_BAR_2 = "foo-bar-2"
const val ŸÈŠ_THÎS_IS_ALLOWED_123 = "Yes this is allowed"
const val Foo = "foo"
const val FooBar2 = "foo-bar-2"
const val ŸèšThîsIsAllowed123 = "Yes this is allowed""#;
        let t = lint(ID, code);
        t.assert_violations(&[
        (1, 11, "Property name should use the screaming snake case notation when the value can not be changed"),
        (5, 11, "Property name should use the screaming snake case notation when the value can not be changed"),
        (6, 11, "Property name should use the screaming snake case notation when the value can not be changed"),
        (7, 11, "Property name should use the screaming snake case notation when the value can not be changed"),
    ]);
    }

    /// Given the pascal_case constant naming style, and a const property name not in pascal_case notation then do emit
    #[test]
    fn given_the_pascal_case_constant_naming_style_and_a_const_property_name_not_in_pascal_case_n()
    {
        let code = r#"const val foo = "foo"
const val FOO = "foo"
const val FOO_BAR_2 = "foo-bar-2"
const val ŸÈŠ_THÎS_IS_ALLOWED_123 = "Yes this is allowed"
const val Foo = "foo"
const val FooBar2 = "foo-bar-2"
const val ŸèšThîsIsAllowed123 = "Yes this is allowed""#;
        let t = lint(ID, code).prop("constantNamingStyle", "pascal_case");
        t.assert_violations(&[
        (1, 11, "Property name should use the pascal case notation when the value can not be changed"),
        (3, 11, "Property name should use the pascal case notation when the value can not be changed"),
        (4, 11, "Property name should use the pascal case notation when the value can not be changed"),
    ]);
    }

    /// Issue 2140 - Given a top level val property name not in screaming case notation then do not emit as it can not be reliably be determined whether the value is (deeply) immutable
    #[test]
    fn issue_2140_given_a_top_level_val_property_name_not_in_screaming_case_notation_then_do_not() {
        let code = r#"val foo = Foo()
val FOO_BAR = FooBar()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2140 - Given an object val property name not having a custom get function and not in screaming case notation then do not emit as it can not be reliably be determined whether the value is (deeply) immutable
    #[test]
    fn issue_2140_given_an_object_val_property_name_not_having_a_custom_get_function_and_not_in_s()
    {
        let code = r#"class Foo {
    companion object {
        val foo = Foo()
        val FOO_BAR = FooBar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an object override val property name not having a custom get function and not in screaming case notation then do not emit
    #[test]
    fn given_an_object_override_val_property_name_not_having_a_custom_get_function_and_not_in_scr()
    {
        let code = r#"open class Foo {
    open val foo = "foo"
}

val BAR = object : Foo() {
    override val foo = "bar"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an object val property name having a custom get function and not in screaming case notation then do not emit
    #[test]
    fn given_an_object_val_property_name_having_a_custom_get_function_and_not_in_screaming_case_n()
    {
        let code = r#"class Foo {
    companion object {
        val foo
            get() = foobar() // Lint can not check whether data is immutable
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a top level property extension function having a custom get function and not in screaming case notation then do not emit
    #[test]
    fn given_a_top_level_property_extension_function_having_a_custom_get_function_and_not_in_scre()
    {
        let code = r#"val fooBar1: Any
    get() = foobar() // Lint can not check whether data is immutable
val fooBar2
    inline get() = foobar() // Lint can not check whether data is immutable
val fooBar3
    @Bar get() = foobar() // Lint can not check whether data is immutable"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a local variable then do not emit
    #[test]
    fn given_a_local_variable_then_do_not_emit() {
        let code = r#"fun foo() {
    val bar2 = "bar"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a property with a disallowed name which is suppressed
    #[test]
    fn given_a_property_with_a_disallowed_name_which_is_suppressed() {
        {
            // suppressionName = 'ktlint:standard:property-naming'
            let code = r#"@Suppress("ktlint:standard:property-naming")
val foo = Foo()"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // suppressionName = 'PropertyName'
            let code = r#"@Suppress("PropertyName")
val foo = Foo()"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Issue 2017 - Given property is serialVersionUID > Given property is present in companion object
    #[test]
    fn issue_2017_given_property_is_serialversionuid_given_property_is_present_in_companion_objec()
    {
        let code = r#"class Foo1 {
    companion object {
        private const val serialVersionUID: Long = 123
    }
}
class Foo2 {
    companion object {
        private const val serialVersionUID = 123L
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2017 - Given property is serialVersionUID > Given property defined object is private const
    #[test]
    fn issue_2017_given_property_is_serialversionuid_given_property_defined_object_is_private_con()
    {
        let code = r#"object Foo1 {
    private const val serialVersionUID: Long = 123
}
object Foo2 {
    private const val serialVersionUID = 123L
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    #[test]
    fn issue_2352_given_a_keyword_then_allow_it_to_be_wrapped_between_backticks() {
        // `ktTokens()`: KEYWORDS + SOFT_KEYWORDS without AS_SAFE, NOT_IN, NOT_IS.
        for keyword in KEYWORDS {
            let code = format!(
            "var `{keyword}` = \"some-value\"\nfun foo() {{\n    var `{keyword}` = \"some-value\"\n    val `{keyword}` = \"some-value\"\n}}"
        );
            lint(ID, &code).assert_no_violations();
        }
    }

    #[test]
    fn ktlint_allowed_examples() {
        let code = r#"val foo1 = Foo() // In case developer want to communicate that Foo is mutable
val FOO1 = Foo() // In case developer want to communicate that Foo is deeply immutable

const val FOO_BAR = "FOO-BAR" // By definition deeply immutable

var foo2: Foo = Foo() // By definition not immutable

class Bar {
    val foo1 = "foo1" // Class properties always start with lowercase, const is not allowed

    const val FOO_BAR = "FOO-BAR" // By definition deeply immutable

    var foo2: Foo = Foo() // By definition not immutable

    companion object {
        val foo1 = Foo() // In case developer want to communicate that Foo is mutable
        val FOO1 = Foo() // In case developer want to communicate that Foo is deeply immutable
    }
}"#;
        lint(ID, code).assert_no_violations();
    }

    #[test]
    fn ktlint_disallowed_examples() {
        let code = r#"const val fooBar = "FOO-BAR" // By definition deeply immutable

var FOO2: Foo = Foo() // By definition not immutable

class Bar {
    val FOO_BAR = "FOO-BAR" // Class properties always start with lowercase, const is not allowed
}"#;
        lint(ID, code).assert_violations(&[
        (1, 11, "Property name should use the screaming snake case notation when the value can not be changed"),
        (3, 5, "Property name should start with a lowercase letter and use camel case"),
        (6, 9, "Property name should start with a lowercase letter and use camel case"),
    ]);
    }

    #[test]
    fn given_a_property_name_suppressed_via_propertyname_then_also_suppress_the_ktlint_violation() {
        let code = r#"class Foo {
    @Suppress("PropertyName")
    var FOO = "foo"
}"#;
        lint(ID, code).assert_no_violations();
    }

    // ktlint maps the IntelliJ inspection ids `ConstPropertyName`, `PrivatePropertyName` and
    // `ObjectPropertyName` to this rule; detekt only honours its own rule id (and configured
    // aliases), so under the wrapper these findings are reported.
    #[test]
    fn issue_2441_given_a_property_name_suppressed_via_constpropertyname_then_also_suppress_the_k()
    {
        let code = r#"interface Bar {
    companion object {
        @Suppress("ConstPropertyName")
        const val bar: String = ""
    }
}"#;
        lint(ID, code).assert_violations(&[(
        4,
        19,
        "Property name should use the screaming snake case notation when the value can not be changed",
    )]);
    }

    #[test]
    fn issue_2612_given_a_property_name_suppressed_via_privatepropertyname_then_also_suppress_the()
    {
        let code = r#"class Foo {
    @Suppress("PrivatePropertyName")
    private val Bar = "Bar"
}"#;
        lint(ID, code).assert_violations(&[(
            3,
            17,
            "Property name should start with a lowercase letter and use camel case",
        )]);
    }

    #[test]
    fn issue_2612_given_a_property_name_suppressed_via_objectpropertyname_then_also_suppress_the() {
        let code = r#"@Suppress("ObjectPropertyName")
private const val _Foo_Bar = """#;
        lint(ID, code).assert_violations(&[(
        2,
        19,
        "Property name should use the screaming snake case notation when the value can not be changed",
    )]);
    }

    #[test]
    fn wrapper_invalid_and_upper_case_constant_naming_style() {
        // An invalid value falls back to the property default; values are lower-cased.
        lint(ID, "const val Foo = 1").prop("constantNamingStyle", "foo").assert_violations(&[(
        1,
        11,
        "Property name should use the screaming snake case notation when the value can not be changed",
    )]);
        lint(ID, "const val Foo = 1")
            .prop("constantNamingStyle", "PASCAL_CASE")
            .assert_no_violations();
    }
}
