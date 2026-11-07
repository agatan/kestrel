//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/KdocRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper Kdoc.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Kdoc",
            rule_set: RULE_SET,
            description: "Only allow KDoc when comments are in a location that can be converted to public documentation",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(Kdoc { meta: meta.clone() }),
    }
}

struct Kdoc {
    meta: RuleMeta,
}

impl Rule for Kdoc {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(DOC_COMMENT) {
            let Some(parent) = tree.parent(node) else { continue };
            let pk = tree.kind(parent);
            if matches!(pk, CLASS | ENUM_ENTRY | FUN | OBJECT_DECLARATION | PROPERTY | SECONDARY_CONSTRUCTOR | TYPEALIAS | VALUE_PARAMETER) {
                if tree.first_child(parent) != Some(node) {
                    emit(ctx, node, tree.start(node), format!("A KDoc is allowed only at start of '{}'", pk.debug_name().to_lowercase()));
                }
            } else if pk == KT_FILE {
                emit(ctx, node, tree.start(node), "A dangling toplevel KDoc is not allowed");
            } else {
                emit(ctx, node, tree.start(node), format!("A KDoc is not allowed inside '{}'", pk.debug_name().to_lowercase()));
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/KdocRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "Kdoc";

/// A KDoc is allowed
#[test]
fn a_kdoc_is_allowed() {
    {
    // annotatedConstruct = 'class Foo'
        let code = r#"/**
 * Some Foo Kdoc
 */
 class Foo"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
    {
    // annotatedConstruct = 'enum class Foo'
        let code = r#"/**
 * Some Foo Kdoc
 */
 enum class Foo"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
    {
    // annotatedConstruct = 'interface Foo'
        let code = r#"/**
 * Some Foo Kdoc
 */
 interface Foo"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
    {
    // annotatedConstruct = 'fun foo()'
        let code = r#"/**
 * Some Foo Kdoc
 */
 fun foo()"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
    {
    // annotatedConstruct = 'val foo: Foo'
        let code = r#"/**
 * Some Foo Kdoc
 */
 val foo: Foo"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
    {
    // annotatedConstruct = 'object foo: Foo'
        let code = r#"/**
 * Some Foo Kdoc
 */
 object foo: Foo"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
    {
    // annotatedConstruct = 'typealias FooBar = (Foo) -> Bar'
        let code = r#"/**
 * Some Foo Kdoc
 */
 typealias FooBar = (Foo) -> Bar"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}

/// A KDoc is allowed on a class parameter
#[test]
fn a_kdoc_is_allowed_on_a_class_parameter() {
    let code = r#"class Foo(
    /**
     * Some bar Kdoc
     */
     val bar: Bar
 )"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// A KDoc is allowed on a secondary class constructor
#[test]
fn a_kdoc_is_allowed_on_a_secondary_class_constructor() {
    let code = r#"class Foo {
    /**
     * Some bar KDoc
     */
    constructor() : this()
 }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// A KDoc is allowed on a class property
#[test]
fn a_kdoc_is_allowed_on_a_class_property() {
    let code = r#"class Foo {
    /**
     * Some bar KDoc
     */
    val bar: Bar
 }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// A KDoc is allowed on an enum entry
#[test]
fn a_kdoc_is_allowed_on_an_enum_entry() {
    let code = r#"enum class Foo {
    /**
     * Some bar Kdoc
     */
     BAR
 }"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// A dangling KDoc is not allowed
#[test]
fn a_dangling_kdoc_is_not_allowed() {
    let code = r#"/**
 * Some Foo Kdoc
 */"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 1, "A dangling toplevel KDoc is not allowed")]);
}

/// A KDoc comment in between code elements on the same line should start and end on a new line but is not autocorrected
#[test]
fn a_kdoc_comment_in_between_code_elements_on_the_same_line_should_start_and_end_on_a_new_lin() {
    let code = r#"val foo /** Some KDoc comment */ = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "A KDoc is allowed only at start of 'property'")]);
}

/// Given a KDoc comment containing a new line and the block is preceded and followed by other code elements then raise lint errors but do not autocorrect
#[test]
fn given_a_kdoc_comment_containing_a_new_line_and_the_block_is_preceded_and_followed_by_other() {
    let code = r#"val foo /**
some KDoc comment
*/ = "foo""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "A KDoc is allowed only at start of 'property'")]);
}

/// Given a kdoc as child of type argument list
#[test]
fn given_a_kdoc_as_child_of_type_argument_list() {
    let code = r#"val fooBar: FooBar<
    /** some comment */
    Foo, Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 5, "A KDoc is not allowed inside 'type_argument_list'")]);
}

/// Given a kdoc inside a type projection
#[test]
fn given_a_kdoc_inside_a_type_projection() {
    let code = r#"fun Foo<out /** some comment */ Any>.foo() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 13, "A KDoc is not allowed inside 'type_projection'")]);
}

/// Given a kdoc as child of type parameter list
#[test]
fn given_a_kdoc_as_child_of_type_parameter_list() {
    let code = r#"class Foo<
    /** some comment */
    Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 5, "A KDoc is not allowed inside 'type_parameter_list'")]);
}

/// Given a kdoc inside a type parameter
#[test]
fn given_a_kdoc_inside_a_type_parameter() {
    let code = r#"class Foo<in /** some comment */ Bar>"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 14, "A KDoc is not allowed inside 'type_parameter'")]);
}

/// Given a kdoc as child of value argument list
#[test]
fn given_a_kdoc_as_child_of_value_argument_list() {
    let code = r#"val foo = foo(
    /** some comment */
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 5, "A KDoc is not allowed inside 'value_argument_list'")]);
}

/// Given a kdoc inside a value argument
#[test]
fn given_a_kdoc_inside_a_value_argument() {
    let code = r#"val foo = foo(
    bar /** some comment */ = "bar"
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 9, "A KDoc is not allowed inside 'value_argument'")]);
}

/// Given a comment inside value parameter ast node
#[test]
fn given_a_comment_inside_value_parameter_ast_node() {
    let code = r#"class Foo1(
    val bar:
        // some comment
        Bar
)
class Foo2(
    val bar: /* some comment */ Bar
)
class Foo3(
    val bar: /** some comment */ Bar
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(10, 14, "A KDoc is allowed only at start of 'value_parameter'")]);
}

/// Given a kdoc as child of value parameter list
#[test]
fn given_a_kdoc_as_child_of_value_parameter_list() {
    let code = r#"class Foo(
    /** some comment */
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 5, "A KDoc is not allowed inside 'value_parameter_list'")]);
}

}
