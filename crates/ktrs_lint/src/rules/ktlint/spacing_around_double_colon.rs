//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundDoubleColonRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundDoubleColon.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, remove, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundDoubleColon",
            rule_set: RULE_SET,
            description: "Reports spaces around double colons",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundDoubleColon { meta: meta.clone() }),
    }
}

struct SpacingAroundDoubleColon {
    meta: RuleMeta,
}

/// `removeSelf(removeSingleWhiteSpace)`.
fn remove_self(tree: &SyntaxTree, ws: NodeId, remove_single_white_space: bool) -> Edit {
    if remove_single_white_space {
        let text = tree.node_text(ws);
        // Whitespace characters are ASCII, so dropping the last byte drops the last char.
        replace(tree, ws, &text[..text.len() - 1])
    } else {
        remove(tree, ws)
    }
}

impl Rule for SpacingAroundDoubleColon {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(COLONCOLON) {
            let prev_leaf = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space(*p));
            let next_leaf = tree.kt_next_leaf(node).filter(|n| tree.is_white_space(*n));

            let mut remove_single_white_space = false;
            let spacing_before = match prev_leaf {
                // Clazz::class
                Some(_) if tree.is_part_of(node, CLASS_LITERAL_EXPRESSION) => true,
                // String::length, ::isOdd
                Some(p) if tree.is_part_of(node, CALLABLE_REFERENCE_EXPRESSION) => {
                    if tree.prev_sibling(node).is_none() {
                        // compose(length, ::isOdd), val predicate = ::isOdd
                        remove_single_white_space = true;
                        tree.is_white_space_without_newline(p) && tree.text_len(p) > 1
                    } else {
                        // String::length, List<String>::isEmpty
                        tree.is_white_space_without_newline(p)
                    }
                }
                _ => false,
            };
            let spacing_before = spacing_before.then_some(prev_leaf).flatten();
            match (spacing_before, next_leaf) {
                (Some(p), Some(n)) => emit_with_fix(ctx, node, tree.start(node), "Unexpected spacing around \"::\"", || {
                    vec![remove_self(tree, p, remove_single_white_space), remove(tree, n)]
                }),
                (Some(p), None) => emit_with_fix(ctx, node, tree.start(p), "Unexpected spacing before \"::\"", || {
                    vec![remove_self(tree, p, remove_single_white_space)]
                }),
                (None, Some(n)) => {
                    emit_with_fix(ctx, node, tree.start(n), "Unexpected spacing after \"::\"", || vec![remove(tree, n)])
                }
                (None, None) => {}
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundDoubleColonRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundDoubleColon";

    /// Given some variable declarations holding a class literal reference
    #[test]
    fn given_some_variable_declarations_holding_a_class_literal_reference() {
        let code = r#"class Foo
val foo1 = Foo::class
val foo2 = Foo ::class
val foo3 = Foo:: class
val foo4 = Foo :: class
val foo5 = Foo::
    class"#;
        let formattedcode = r#"class Foo
val foo1 = Foo::class
val foo2 = Foo::class
val foo3 = Foo::class
val foo4 = Foo::class
val foo5 = Foo::class"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 15, "Unexpected spacing before \"::\""),
            (4, 17, "Unexpected spacing after \"::\""),
            (5, 16, "Unexpected spacing around \"::\""),
            (6, 17, "Unexpected spacing after \"::\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some callable reference expressions on a basic type
    #[test]
    fn given_some_callable_reference_expressions_on_a_basic_type() {
        let code = r#"fun foo(string: String) = string == "foo"
val predicateA: (String) -> Boolean = :: foo
val predicateB: (String) -> Boolean =  ::foo
val predicateC: (String) -> Boolean =  :: foo
val predicateD: (String) -> Boolean = ::foo
val predicateE: (String) -> Boolean =
    ::foo
val predicateF: (String) -> Boolean = ::
    foo"#;
        let formattedcode = r#"fun foo(string: String) = string == "foo"
val predicateA: (String) -> Boolean = ::foo
val predicateB: (String) -> Boolean = ::foo
val predicateC: (String) -> Boolean = ::foo
val predicateD: (String) -> Boolean = ::foo
val predicateE: (String) -> Boolean =
    ::foo
val predicateF: (String) -> Boolean = ::foo"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 41, "Unexpected spacing after \"::\""),
            (3, 38, "Unexpected spacing before \"::\""),
            (4, 40, "Unexpected spacing around \"::\""),
            (8, 41, "Unexpected spacing after \"::\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some callable reference expressions on a complex type
    #[test]
    fn given_some_callable_reference_expressions_on_a_complex_type() {
        let code = r#"val isEmptyStringList: List<String>.() -> Boolean = List<String> :: isEmpty
val isNotEmptyStringList: List<String>.() -> Boolean = List<String>::isNotEmpty"#;
        let formattedcode = r#"val isEmptyStringList: List<String>.() -> Boolean = List<String>::isEmpty
val isNotEmptyStringList: List<String>.() -> Boolean = List<String>::isNotEmpty"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 66, "Unexpected spacing around \"::\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an if-statement invoking a callable reference expression
    #[test]
    fn given_an_if_statement_invoking_a_callable_reference_expression() {
        let code = r#"fun foo(string: String) = string == "foo"
fun main() {
    if (true == ::foo.invoke("")) {
        // do stuff
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some callable reference expressions passed as function argument
    #[test]
    fn given_some_callable_reference_expressions_passed_as_function_argument() {
        let code = r#"class Foo
fun bar(foo: KFunction0<Foo>) = println(foo())
fun main() {
    bar(::Foo)
    bar(:: Foo)
    bar(
        ::
        Foo
    )
}"#;
        let formattedcode = r#"class Foo
fun bar(foo: KFunction0<Foo>) = println(foo())
fun main() {
    bar(::Foo)
    bar(::Foo)
    bar(
        ::Foo
    )
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 11, "Unexpected spacing after \"::\""),
            (7, 11, "Unexpected spacing after \"::\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some callable reference expressions passed in chained method
    #[test]
    fn given_some_callable_reference_expressions_passed_in_chained_method() {
        let code = r#"fun foo(string: String) = string == "foo"
fun main() {
    listOf("foo", "bar", "foobar")
        .map(String::length)
        .map(String:: length)
        .map(String ::length)
        .map(String :: length)
}"#;
        let formattedcode = r#"fun foo(string: String) = string == "foo"
fun main() {
    listOf("foo", "bar", "foobar")
        .map(String::length)
        .map(String::length)
        .map(String::length)
        .map(String::length)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (5, 22, "Unexpected spacing after \"::\""),
            (6, 20, "Unexpected spacing before \"::\""),
            (7, 21, "Unexpected spacing around \"::\""),
        ]);
        t.assert_formatted(formattedcode);
    }
}
