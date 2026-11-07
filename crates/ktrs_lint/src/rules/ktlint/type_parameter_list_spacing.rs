//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeParameterListSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Settings from detekt-rules-ktlint-wrapper TypeParameterListSpacing.kt (detekt contributors;
//! Apache License 2.0): `indentSize` (and the rule set's `indentStyle`).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, remove, replace, upsert_whitespace_before, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeParameterListSpacing",
            rule_set: RULE_SET,
            description: "Check spacing after a type parameter list in function and class declarations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(TypeParameterListSpacing { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct TypeParameterListSpacing {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

/// `visitWhitespace(node, emit, expectedWhitespace)` reporting on the visited type parameter
/// list `visited`.
fn visit_whitespace(ctx: &mut FileContext<'_>, visited: NodeId, ws: NodeId, expected: &str) {
    let tree = ctx.tree;
    if tree.node_text(ws) == expected {
        return;
    }
    if expected.is_empty() {
        emit_with_fix(ctx, visited, tree.start(ws), "No whitespace expected", || vec![remove(tree, ws)]);
    } else if tree.is_white_space_without_newline(ws) && expected.starts_with('\n') {
        emit_with_fix(ctx, visited, tree.start(ws), "Expected a newline", || vec![replace(tree, ws, expected)]);
    } else if expected == " " {
        emit_with_fix(ctx, visited, tree.start(ws), "Expected a single space", || vec![replace(tree, ws, expected)]);
    }
}

/// `singleSpaceExpected(node)`.
fn single_space_expected(ctx: &mut FileContext<'_>, visited: NodeId, node: NodeId) {
    let tree = ctx.tree;
    if tree.node_text(node) == " " {
        return;
    }
    if tree.is_white_space_with_newline(node) {
        emit_with_fix(ctx, visited, tree.start(node), "Expected a single space instead of newline", || {
            vec![replace(tree, node, " ")]
        });
    } else {
        emit_with_fix(ctx, visited, tree.start(node), "Expected a single space", || {
            vec![upsert_whitespace_before(tree, node, " ")]
        });
    }
}

impl TypeParameterListSpacing {
    fn visit_class_declaration(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // No white space expected between class name and parameter list
        //     class Bar <T>
        if let Some(ws) = tree.prev_sibling(node).filter(|p| tree.is_white_space(*p)) {
            visit_whitespace(ctx, node, ws, "");
        }

        // No white space expected between parameter type list and the constructor except when
        // followed by compound constructor
        //     class Bar<T> (...)
        let next_ws = tree.next_sibling(node).filter(|n| tree.is_white_space(*n));
        if let Some(ws) = next_ws {
            match tree.next_code_sibling(ws).filter(|c| tree.kind(*c) == PRIMARY_CONSTRUCTOR) {
                Some(constructor) if tree.find_child(constructor, CONSTRUCTOR_KEYWORD).is_some() => {
                    // A newline is acceptable before (the modifier list of) the constructor; on the
                    // same line a single space is expected: `class Bar<T> constructor(...)`.
                    if !tree.is_white_space_with_newline(ws) && tree.node_text(ws) != " " {
                        emit_with_fix(ctx, node, tree.start(ws), "Expected a single space", || {
                            vec![upsert_whitespace_before(tree, ws, " ")]
                        });
                    }
                }
                Some(_) => visit_whitespace(ctx, node, ws, ""),
                None => {}
            }
        }

        // No white space expected between parameter type list and class body when constructor is
        // missing
        //    class Bar<T> {
        if let Some(ws) = next_ws.filter(|ws| tree.next_code_sibling(*ws).is_some_and(|c| tree.kind(c) == CLASS_BODY)) {
            single_space_expected(ctx, node, ws);
        }
    }

    fn visit_type_alias_declaration(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // No white space expected between typealias keyword name and parameter list
        //     typealias Bar <T>
        if let Some(ws) = tree.prev_sibling(node).filter(|p| tree.is_white_space(*p)) {
            visit_whitespace(ctx, node, ws, "");
        }

        // No white space expected between parameter type list and equals sign
        //    typealias Bar<T> = ...
        if let Some(ws) = tree
            .next_sibling(node)
            .filter(|n| tree.is_white_space(*n) && tree.next_code_sibling(*n).is_some_and(|c| tree.kind(c) == EQ))
        {
            single_space_expected(ctx, node, ws);
        }
    }

    fn visit_function_declaration(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // Single space expected before type parameter list of function
        //    fun<T> foo(...)
        if let Some(prev_leaf) = tree.kt_prev_leaf(node) {
            if tree.is_white_space(prev_leaf) {
                single_space_expected(ctx, node, prev_leaf);
            } else if let Some(first) = tree.first_child(node) {
                single_space_expected(ctx, node, first);
            }
        }

        // Single space expected after type parameter list of function
        //   fun <T>foo(...)
        //   fun <T>List<T>foo(...)
        if let Some(next_leaf) = tree.last_child(node).and_then(|l| tree.kt_next_leaf(l)) {
            single_space_expected(ctx, node, next_leaf);
        }
    }

    fn visit_inside_type_parameter_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let expected_whitespace = || {
            if tree.text_contains(node, '\n') {
                self.indent_config.child_indent_of(tree, node)
            } else {
                String::new()
            }
        };
        if let Some(ws) = tree.find_child(node, LT).and_then(|lt| tree.next_sibling(lt)).filter(|n| tree.is_white_space(*n)) {
            visit_whitespace(ctx, node, ws, &expected_whitespace());
        }
        if let Some(ws) = tree.find_child(node, GT).and_then(|gt| tree.prev_sibling(gt)).filter(|p| tree.is_white_space(*p)) {
            visit_whitespace(ctx, node, ws, &expected_whitespace());
        }
    }
}

impl Rule for TypeParameterListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(TYPE_PARAMETER_LIST) {
            let tree = ctx.tree;
            match tree.parent(node).map(|p| tree.kind(p)) {
                Some(CLASS) => self.visit_class_declaration(ctx, node),
                Some(TYPEALIAS) => self.visit_type_alias_declaration(ctx, node),
                Some(FUN) => self.visit_function_declaration(ctx, node),
                _ => {}
            }
            self.visit_inside_type_parameter_list(ctx, node);
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TypeParameterListSpacingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "TypeParameterListSpacing";

    /// Given a type parameter list followed by a comment then it can be ignored as it will be handled by the discouraged-comment-location rule
    #[test]
    fn given_a_type_parameter_list_followed_by_a_comment_then_it_can_be_ignored_as_it_will_be_han() {
        let code = r#"fun <T> // some-comment but it also applies to a block comment or KDoc
foo1(t: T) = "some-result""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a type parameter list in a function declaration not preceded or followed by a space then add a single white space
    #[test]
    fn given_a_type_parameter_list_in_a_function_declaration_not_preceded_or_followed_by_a_space() {
        let code = r#"fun<T> foo1(t: T) = "some-result"
fun <T>foo2(t: T) = "some-result"
fun<T>foo3(t: T) = "some-result""#;
        let formattedcode = r#"fun <T> foo1(t: T) = "some-result"
fun <T> foo2(t: T) = "some-result"
fun <T> foo3(t: T) = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 4, "Expected a single space"),
            (2, 8, "Expected a single space"),
            (3, 4, "Expected a single space"),
            (3, 7, "Expected a single space"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type parameter list in a function declaration preceded or followed by too many spaces then the redundant spaces are removed
    #[test]
    fn given_a_type_parameter_list_in_a_function_declaration_preceded_or_followed_by_too_many_spa() {
        let code = r#"fun  <T> foo1(t: T) = "some-result"
fun <T>  foo2(t: T) = "some-result"
fun  <T>  foo3(t: T) = "some-result""#;
        let formattedcode = r#"fun <T> foo1(t: T) = "some-result"
fun <T> foo2(t: T) = "some-result"
fun <T> foo3(t: T) = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 4, "Expected a single space"),
            (2, 8, "Expected a single space"),
            (3, 4, "Expected a single space"),
            (3, 9, "Expected a single space"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a type parameter list in a function declaration preceded or followed by a newline then replace with a single space
    #[test]
    fn given_a_type_parameter_list_in_a_function_declaration_preceded_or_followed_by_a_newline_th() {
        let code = r#"fun
<T> foo1(t: T) = "some-result"
fun <T>
foo2(t: T) = "some-result"
fun
<T>
foo3(t: T) = "some-result""#;
        let formattedcode = r#"fun <T> foo1(t: T) = "some-result"
fun <T> foo2(t: T) = "some-result"
fun <T> foo3(t: T) = "some-result""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 4, "Expected a single space instead of newline"),
            (3, 8, "Expected a single space instead of newline"),
            (5, 4, "Expected a single space instead of newline"),
            (6, 4, "Expected a single space instead of newline"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function with a type parameter list and type reference not separated by space then add the missing space
    #[test]
    fn given_a_function_with_a_type_parameter_list_and_type_reference_not_separated_by_space_then() {
        let code = r#"fun main() {
    fun <T>List<T>.head() {}
}"#;
        let formattedcode = r#"fun main() {
    fun <T> List<T>.head() {}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 12, "Expected a single space")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class or interface definition with a type parameter list followed by multiple spaces then the redundant spaces are removed
    #[test]
    fn given_a_class_or_interface_definition_with_a_type_parameter_list_followed_by_multiple_spac() {
        let code = r#"class Bar<T>  {
    val bar: T? = null
}
interface foo<T>  {
    fun bar(t: T)
}"#;
        let formattedcode = r#"class Bar<T> {
    val bar: T? = null
}
interface foo<T> {
    fun bar(t: T)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 13, "Expected a single space"),
            (4, 17, "Expected a single space"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class or interface definition with a type parameter list followed by a newline then replace the newline with a space
    #[test]
    fn given_a_class_or_interface_definition_with_a_type_parameter_list_followed_by_a_newline_the() {
        let code = r#"class Bar<T>
{
    val bar: T? = null
}
interface foo<T>
{
    fun bar(t: T)
}"#;
        let formattedcode = r#"class Bar<T> {
    val bar: T? = null
}
interface foo<T> {
    fun bar(t: T)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 13, "Expected a single space instead of newline"),
            (5, 17, "Expected a single space instead of newline"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class definition with a type parameter list followed by one space and a compound constructor then do not remove the space
    #[test]
    fn given_a_class_definition_with_a_type_parameter_list_followed_by_one_space_and_a_compound_c() {
        let code = r#"class Foo1<Bar> constructor() {}
class Foo2<Bar> actual constructor() {}
class Foo3<Bar> private constructor() {}
class Foo4<Bar> internal constructor() {}
class Foo5<Bar> @FooBar constructor() {}
class Foo6<Bar> @FooBar internal constructor() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class definition with a type parameter list followed by too many spaces and a compound constructor then replace with single space
    #[test]
    fn given_a_class_definition_with_a_type_parameter_list_followed_by_too_many_spaces_and_a_comp() {
        let code = r#"class Foo1<Bar>  constructor() {}
class Foo2<Bar>  actual constructor() {}
class Foo3<Bar>  private constructor() {}
class Foo4<Bar>  internal constructor() {}
class Foo5<Bar>  @FooBar constructor() {}
class Foo6<Bar>  @FooBar internal constructor() {}"#;
        let formattedcode = r#"class Foo1<Bar> constructor() {}
class Foo2<Bar> actual constructor() {}
class Foo3<Bar> private constructor() {}
class Foo4<Bar> internal constructor() {}
class Foo5<Bar> @FooBar constructor() {}
class Foo6<Bar> @FooBar internal constructor() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 16, "Expected a single space"),
            (2, 16, "Expected a single space"),
            (3, 16, "Expected a single space"),
            (4, 16, "Expected a single space"),
            (5, 16, "Expected a single space"),
            (6, 16, "Expected a single space"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a class definition with a type parameter list followed by a parameter list then the redundant spaces are removed
    #[test]
    fn given_a_class_definition_with_a_type_parameter_list_followed_by_a_parameter_list_then_the() {
        let code = r#"class Bar <T> (val t: T)"#;
        let formattedcode = r#"class Bar<T>(val t: T)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 10, "No whitespace expected"),
            (1, 14, "No whitespace expected"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Give a type parameter list containing a space after the opening angle bracket then remove it
    #[test]
    fn give_a_type_parameter_list_containing_a_space_after_the_opening_angle_bracket_then_remove() {
        let code = r#"fun < T> foo(): T {}
class Bar< T>(val t: T)"#;
        let formattedcode = r#"fun <T> foo(): T {}
class Bar<T>(val t: T)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 6, "No whitespace expected"),
            (2, 11, "No whitespace expected"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Give a type parameter list containing a space before the closing angle bracket then remove it
    #[test]
    fn give_a_type_parameter_list_containing_a_space_before_the_closing_angle_bracket_then_remove() {
        let code = r#"fun <T > foo(): T {}
class Bar<T >(val t: T)"#;
        let formattedcode = r#"fun <T> foo(): T {}
class Bar<T>(val t: T)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 7, "No whitespace expected"),
            (2, 12, "No whitespace expected"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a typealias definition with a type parameter list followed by a parameter list then the redundant spaces are removed
    #[test]
    fn given_a_typealias_definition_with_a_type_parameter_list_followed_by_a_parameter_list_then() {
        let code = r#"typealias Bar  <T>  = () -> T"#;
        let formattedcode = r#"typealias Bar<T> = () -> T"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 14, "No whitespace expected"),
            (1, 19, "Expected a single space"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Issue 1867 - Given a function with multiline type parameter list which is correctly formatted then do not report a violation
    #[test]
    fn issue_1867_given_a_function_with_multiline_type_parameter_list_which_is_correctly_formatte() {
        let code = r#"fun <
    Foo,
    Bar,
    > foobar()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2299 - Given a class with multiline type parameter list which is correctly formatted then do not report a violation
    #[test]
    fn issue_2299_given_a_class_with_multiline_type_parameter_list_which_is_correctly_formatted_t() {
        let code = r#"class FooBar<
    Foo,
    Bar,
>"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a class with an annotated constructor on a separate line then do not report a violation
    #[test]
    fn given_a_class_with_an_annotated_constructor_on_a_separate_line_then_do_not_report_a_violat() {
        let code = r#"class Foo<out T>
    @Bar
    constructor(val value: T?) : FooBar<T>()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2360 - Given a class with a KDoc on an explicit constructor starting on a separate line then do not report a violation
    #[test]
    fn issue_2360_given_a_class_with_a_kdoc_on_an_explicit_constructor_starting_on_a_separate_lin() {
        let code = r#"class Foo<T>
/**
 * some-comment
 */
constructor(param: T)"#;
        let t = lint(ID, code).code_style("android_studio");
        t.assert_no_violations();
    }

    /// Given a class with an annotated constructor on same line as parameter type list then do not report a violation
    #[test]
    fn given_a_class_with_an_annotated_constructor_on_same_line_as_parameter_type_list_then_do_no() {
        let code = r#"class Foo<out T> @Bar constructor(val value: T?) : FooBar<T>()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2360
    #[test]
    fn issue_2360() {
        let code = r#"class Foo<out T> @Bar constructor(val value: T?) : FooBar<T>()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
