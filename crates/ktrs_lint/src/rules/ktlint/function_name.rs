//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionNamingRule.kt
//! and rules/internal/RegExIgnoringDiacriticsAndStrokesOnLetters.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper configuration from detekt-rules-ktlint-wrapper FunctionName.kt (detekt contributors; Apache License 2.0):
//! the wrapper fixes `ktlint_function_naming_ignore_when_annotated_with` to an empty value, so no annotation exempts a
//! function (`isAnnotatedWithAnyOf` never matches) and that check is omitted here.

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use regex::Regex;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionName",
            rule_set: RULE_SET,
            description:
                "Function name should start with a lowercase letter (except factory methods) and use camel case.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(FunctionName { meta: meta.clone() }),
    }
}

struct FunctionName {
    meta: RuleMeta,
}

/// `"[a-z][A-Za-z\\d]*".regExIgnoringDiacriticsAndStrokesOnLetters()`, anchored like Kotlin `String.matches`.
/// `\d` is ASCII-only in Java regexes.
static VALID_FUNCTION_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Ll}[\p{Lu}\p{Ll}0-9]*$").unwrap());
/// `"(`.*`)|([a-z][A-Za-z\\d_]*)".regExIgnoringDiacriticsAndStrokesOnLetters()`, anchored. Java's `.` does not match
/// line terminators.
static VALID_TEST_FUNCTION_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:(`[^\n\r\u{85}\u{2028}\u{2029}]*`)|(\p{Ll}[\p{Lu}\p{Ll}0-9_]*))$").unwrap());

/// Lowercase debug names of `KtTokens.KEYWORDS` and `KtTokens.SOFT_KEYWORDS` (`AS_SAFE`, `NOT_IN`, `NOT_IS` are
/// filtered out by the rule because they contain uppercase characters).
const KEYWORDS: &[&str] = &[
    "package",
    "as",
    "typealias",
    "class",
    "interface",
    "this",
    "super",
    "val",
    "var",
    "fun",
    "for",
    "null",
    "true",
    "false",
    "is",
    "in",
    "throw",
    "return",
    "break",
    "continue",
    "object",
    "if",
    "else",
    "while",
    "do",
    "try",
    "when",
    "typeof",
    "file",
    "import",
    "where",
    "by",
    "get",
    "set",
    "abstract",
    "enum",
    "contract",
    "open",
    "inner",
    "override",
    "private",
    "public",
    "internal",
    "protected",
    "catch",
    "finally",
    "out",
    "final",
    "vararg",
    "reified",
    "dynamic",
    "companion",
    "constructor",
    "init",
    "sealed",
    "field",
    "property",
    "receiver",
    "param",
    "setparam",
    "delegate",
    "all",
    "lateinit",
    "data",
    "inline",
    "noinline",
    "tailrec",
    "external",
    "annotation",
    "crossinline",
    "const",
    "operator",
    "infix",
    "suspend",
    "expect",
    "actual",
    "value",
    "context",
    "error",
];

const TEST_LIBRARIES: &[&str] = &["io.kotest", "junit.framework", "kotlin.test", "org.junit", "org.testng"];

const MESSAGE: &str = "Function name should start with a lowercase letter (except factory methods) and use camel case";

impl Rule for FunctionName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // ktlint sets `isTestClass` when visiting a matching import directive; only functions visited after it (later in
        // preorder) see the flag.
        let test_import = ctx.nodes(IMPORT_DIRECTIVE).iter().copied().find(|i| {
            let path = import_path(tree, *i);
            !path.is_empty() && TEST_LIBRARIES.iter().any(|lib| path.starts_with(lib))
        });
        for &node in ctx.nodes(FUN) {
            let is_test_class = test_import.is_some_and(|i| i.0 < node.0);
            let identifier = tree.find_child(node, IDENTIFIER);
            let name = identifier.map_or("", |i| tree.node_text(i));
            let skip = is_factory_method(tree, node, identifier)
                || (is_test_class && VALID_TEST_FUNCTION_NAME.is_match(name))
                || VALID_FUNCTION_NAME.is_match(name)
                || is_anonymous_function(tree, node)
                || is_override_function(tree, node);
            if skip {
                continue;
            }
            let Some(identifier) = identifier else { continue };
            // `isTokenKeywordBetweenBackticks`
            if KEYWORDS.contains(&unquote(name)) {
                continue;
            }
            emit(ctx, node, tree.start(identifier), MESSAGE);
        }
    }
}

/// `KtImportDirective.importPath.pathStr`: the imported fq name (identifiers unquoted) plus `.*` for star imports.
fn import_path(tree: &SyntaxTree, import: NodeId) -> String {
    let mut s = String::new();
    let mut seen_keyword = false;
    for c in tree.children(import) {
        match tree.kind(c) {
            IMPORT_KEYWORD => seen_keyword = true,
            IMPORT_ALIAS => break,
            _ if seen_keyword => {
                for d in tree.descendants(c).chain(std::iter::once(c)) {
                    if !tree.is_leaf(d) || !tree.is_code(d) {
                        continue;
                    }
                    match tree.kind(d) {
                        IDENTIFIER => s.push_str(unquote(tree.node_text(d))),
                        DOT | MUL => s.push_str(tree.node_text(d)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    s
}

/// `isFactoryMethod`.
fn is_factory_method(tree: &SyntaxTree, fun: NodeId, identifier: Option<NodeId>) -> bool {
    // `KtNamedFunction.name`: the unquoted identifier.
    let name = identifier.map(|i| unquote(tree.node_text(i)));
    match return_type_reference(tree, fun) {
        // `fun Foo(): Foo = ..`, `fun <T> Foo(action: () -> T): Foo<T> = ..`
        Some(type_reference) => {
            let type_name = tree
                .find_child(type_reference, USER_TYPE)
                .and_then(|u| tree.find_child(u, REFERENCE_EXPRESSION))
                .map(|r| tree.node_text(r));
            name == type_name
        }
        // `fun Foo(value: Bar) = Foo(value.baz())`
        None => name == call_expression_reference_identifier(tree, fun),
    }
}

/// `KtPsiUtil.unquoteIdentifier` / Kotlin `removeSurrounding("`")`.
fn unquote(s: &str) -> &str {
    s.strip_prefix('`').and_then(|s| s.strip_suffix('`')).unwrap_or(s)
}

/// `KtFunction.typeReference`: the first TYPE_REFERENCE child after the COLON.
fn return_type_reference(tree: &SyntaxTree, fun: NodeId) -> Option<NodeId> {
    tree.children(fun).skip_while(|c| tree.kind(*c) != COLON).find(|c| tree.kind(*c) == TYPE_REFERENCE)
}

/// Identifier text of the callee when the body expression is a call expression. `KtNamedFunction.bodyExpression` is the
/// first expression child: the block, or the expression after `=`.
fn call_expression_reference_identifier(tree: &SyntaxTree, fun: NodeId) -> Option<&str> {
    let body = tree
        .children(fun)
        .find(|c| tree.kind(*c) == BLOCK)
        .or_else(|| tree.find_child(fun, EQ).and_then(|eq| tree.next_code_sibling(eq)))?;
    if tree.kind(body) != CALL_EXPRESSION {
        return None;
    }
    let reference = tree.find_child(body, REFERENCE_EXPRESSION)?;
    tree.find_child(reference, IDENTIFIER).map(|i| tree.node_text(i))
}

/// `isAnonymousFunction`.
fn is_anonymous_function(tree: &SyntaxTree, fun: NodeId) -> bool {
    tree.find_child(fun, FUN_KEYWORD)
        .and_then(|k| tree.next_code_sibling(k))
        .is_some_and(|s| tree.kind(s) == VALUE_PARAMETER_LIST)
}

/// `isOverrideFunction`.
fn is_override_function(tree: &SyntaxTree, fun: NodeId) -> bool {
    tree.find_child(fun, MODIFIER_LIST).is_some_and(|ml| tree.children(ml).any(|c| tree.kind(c) == OVERRIDE_KEYWORD))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionNamingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunctionName";

    /// Given a valid function name then do not emit
    #[test]
    fn given_a_valid_function_name_then_do_not_emit() {
        let code = r#"fun foo1() = "foo""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a factory method then do not emit
    #[test]
    fn given_a_factory_method_then_do_not_emit() {
        let code = r#"interface Foo
class FooImpl : Foo
fun Foo(): Foo = FooImpl()
fun Bar.Foo(): Foo = FooImpl()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function name between backticks > Given a file that does not import a class from the JUnit Jupiter then do emit
    #[test]
    fn given_a_function_name_between_backticks_given_a_file_that_does_not_import_a_class_from_the() {
        let code = r#"fun `Some name`() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(
            1,
            5,
            "Function name should start with a lowercase letter (except factory methods) and use camel case",
        )]);
    }

    /// Given a function name between backticks > Given file which imports a class from the JUnit Jupiter then do not emit
    #[test]
    fn given_a_function_name_between_backticks_given_file_which_imports_a_class_from_the_junit_ju() {
        {
            // import = 'org.junit.jupiter.api.Test'
            let code = r#"import org.junit.jupiter.api.Test

class FunTest {
    @Test
    fun `Some descriptive test name`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.api.*'
            let code = r#"import org.junit.jupiter.api.*

class FunTest {
    @Test
    fun `Some descriptive test name`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.*'
            let code = r#"import org.junit.jupiter.*

class FunTest {
    @Test
    fun `Some descriptive test name`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.*'
            let code = r#"import org.junit.*

class FunTest {
    @Test
    fun `Some descriptive test name`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given a function name containing an underscore > Given a file that does not import a class from the JUnit Jupiter then do emit
    #[test]
    fn given_a_function_name_containing_an_underscore_given_a_file_that_does_not_import_a_class_f() {
        let code = r#"fun do_something() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(
            1,
            5,
            "Function name should start with a lowercase letter (except factory methods) and use camel case",
        )]);
    }

    /// Given a function name containing an underscore > Given file which imports a class from the JUnit Jupiter then do not emit
    #[test]
    fn given_a_function_name_containing_an_underscore_given_file_which_imports_a_class_from_the_j() {
        {
            // import = 'io.kotest.*'
            let code = r#"import io.kotest.*

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.api.Test'
            let code = r#"import org.junit.jupiter.api.Test

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.api.*'
            let code = r#"import org.junit.jupiter.api.*

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.*'
            let code = r#"import org.junit.jupiter.*

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.*'
            let code = r#"import org.junit.*

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'kotlin.test.*'
            let code = r#"import kotlin.test.*

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.testng.*'
            let code = r#"import org.testng.*

class FunTest {
    @Test
    fun givenSomeCondition_whenSomeAction_thenExpectation() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given an invalid function name then do emit
    #[test]
    fn given_an_invalid_function_name_then_do_emit() {
        {
            // functionName = 'Foo'
            let code = r#"fun Foo() = "foo""#;
            let t = lint(ID, code);
            t.assert_violations(&[(
                1,
                5,
                "Function name should start with a lowercase letter (except factory methods) and use camel case",
            )]);
        }
        {
            // functionName = 'Foo_Bar'
            let code = r#"fun Foo_Bar() = "foo""#;
            let t = lint(ID, code);
            t.assert_violations(&[(
                1,
                5,
                "Function name should start with a lowercase letter (except factory methods) and use camel case",
            )]);
        }
    }

    /// Given method with a disallowed name which is suppressed
    #[test]
    fn given_method_with_a_disallowed_name_which_is_suppressed() {
        {
            // suppressionName = 'ktlint:standard:function-naming'
            let code = r#"@Suppress("ktlint:standard:function-naming")
fun Foo() {}"#;
            let t = lint(ID, code);
            // Deviation from the ktlint test: ktlint's own suppression ids do not apply under the detekt wrapper.
            t.assert_violations(&[(
                2,
                5,
                "Function name should start with a lowercase letter (except factory methods) and use camel case",
            )]);
        }
        {
            // suppressionName = 'FunctionName' (detekt rule id, handled by detekt's @Suppress)
            let code = r#"@Suppress("FunctionName")
fun Foo() {}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Issue 1757 - Given a function name containing diacritics then do not report a violation on the diacritics
    #[test]
    fn issue_1757_given_a_function_name_containing_diacritics_then_do_not_report_a_violation_on_t() {
        let code = r#"fun ÿèśThîsIsAllowed123() = "foo""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given file which imports a class from the JUnit Jupiter then do not emit
    #[test]
    fn given_file_which_imports_a_class_from_the_junit_jupiter_then_do_not_emit() {
        {
            // import = 'org.junit.jupiter.api.Test'
            let code = r#"import org.junit.jupiter.api.Test

class FunTest {
    @Test
    fun `Ÿèś thîs is allowed 123`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.api.*'
            let code = r#"import org.junit.jupiter.api.*

class FunTest {
    @Test
    fun `Ÿèś thîs is allowed 123`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.jupiter.*'
            let code = r#"import org.junit.jupiter.*

class FunTest {
    @Test
    fun `Ÿèś thîs is allowed 123`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.junit.*'
            let code = r#"import org.junit.*

class FunTest {
    @Test
    fun `Ÿèś thîs is allowed 123`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'kotlin.test.*'
            let code = r#"import kotlin.test.*

class FunTest {
    @Test
    fun `Ÿèś thîs is allowed 123`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // import = 'org.testng.*'
            let code = r#"import org.testng.*

class FunTest {
    @Test
    fun `Ÿèś thîs is allowed 123`() {}
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Issue 2260 - Given an anonymous function in a property assignment
    #[test]
    fn issue_2260_given_an_anonymous_function_in_a_property_assignment() {
        let code = r#"val foo =
    fun(): String {
        return "foo"
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2271 - Given an override fun then do not report a violation of the rule as it might not be possible to change the signature of the rule when defined outside scope of project
    #[test]
    fn issue_2271_given_an_override_fun_then_do_not_report_a_violation_of_the_rule_as_it_might_no() {
        let code = r#"// Assume that Bar is defined outside the scope of the project. As of that the function signature can not be changed to comply
// to the function-naming rule. In case that Bar is defined inside the scope of the project, the violation will still be
// reported in the Bar class/interface itself.
class Foo : Bar {
    override fun Something()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    // Issue 2259 tests ("Given a fun which is to be ignored because it is annotated with a blacklisted annotation", also
    // "... using annotation array") are not ported: they set IGNORE_WHEN_ANNOTATED_WITH_PROPERTY, which the detekt wrapper
    // fixes to "".

    /// Issue 2350 - Given a factory method with generic type
    #[test]
    fn issue_2350_given_a_factory_method_with_generic_type() {
        let code = r#"fun <T> Generics(action: () -> T): Generics<T> = Generics(action())"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2350 - Given a factory method which overloads a class constructor
    #[test]
    fn issue_2350_given_a_factory_method_which_overloads_a_class_constructor() {
        let code = r#"class Foo(value: String)

fun Foo(value: Double) = Foo(value.toString())"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2383 - Given a class with tests in JUnit3 style
    #[test]
    fn issue_2383_given_a_class_with_tests_in_junit3_style() {
        let code = r#"import junit.framework.TestCase

class FooTest : TestCase() {
    fun testFoo_bar() {
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2352 - Given a keyword then allow it to be wrapped between backticks
    #[test]
    fn issue_2352_given_a_keyword_then_allow_it_to_be_wrapped_between_backticks() {
        // `ktTokens()`: KEYWORDS + SOFT_KEYWORDS without AS_SAFE, NOT_IN, NOT_IS.
        for keyword in super::KEYWORDS {
            let code = format!("fun `{keyword}`() = \"foo\"");
            lint(ID, &code).assert_no_violations();
        }
    }
}
