//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TrailingCommaOnCallSiteRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper TrailingCommaOnCallSite.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{bool_with_android_variant, emit_with_fix, insert_at, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TrailingCommaOnCallSite",
            rule_set: RULE_SET,
            description: "Rule to mandate/forbid trailing commas at call sites",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(TrailingCommaOnCallSite { meta: meta.clone(), allow_trailing_comma: bool_with_android_variant(config, "useTrailingCommaOnCallSite", true, false) }),
    }
}

struct TrailingCommaOnCallSite {
    meta: RuleMeta,
    /// `TRAILING_COMMA_ON_CALL_SITE_PROPERTY`.
    allow_trailing_comma: bool,
}

impl Rule for TrailingCommaOnCallSite {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(COLLECTION_LITERAL_EXPRESSION) {
            if let Some(inspect) = tree.children(node).filter(|c| tree.kind(*c) == RBRACKET).last() {
                self.report(ctx, node, inspect);
            }
        }
        for &node in ctx.nodes(INDICES) {
            if let Some(inspect) = tree.children(node).filter(|c| tree.kind(*c) == RBRACKET).last() {
                self.report(ctx, node, inspect);
            }
        }
        for &node in ctx.nodes(TYPE_ARGUMENT_LIST) {
            if let Some(inspect) = tree.find_child(node, GT) {
                self.report(ctx, node, inspect);
            }
        }
        for &node in ctx.nodes(VALUE_ARGUMENT_LIST) {
            if tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL) {
                continue;
            }
            if let Some(inspect) = tree.children(node).filter(|c| tree.kind(*c) == RPAR).last() {
                self.report(ctx, node, inspect);
            }
        }
    }
}

impl TrailingCommaOnCallSite {
    /// `reportAndCorrectTrailingCommaNodeBefore`.
    fn report(&self, ctx: &mut FileContext<'_>, node: NodeId, inspect: NodeId) {
        let tree = ctx.tree;
        let trailing_comma = tree.kt_prev_leaf(inspect).and_then(|p| previous_trailing_comma(tree, p));
        let inspect_text = tree.node_text(inspect);
        if is_multiline(tree, node) {
            match trailing_comma {
                Some(comma) if !self.allow_trailing_comma => {
                    emit_with_fix(ctx, node, tree.start(comma), format!("Unnecessary trailing comma before \"{inspect_text}\""), || {
                        vec![remove(tree, comma)]
                    });
                }
                None if self.allow_trailing_comma => {
                    let Some(prev) = tree.kt_prev_code_leaf(inspect) else { return };
                    emit_with_fix(ctx, node, tree.end(prev), format!("Missing trailing comma before \"{inspect_text}\""), || {
                        tree.prev_code_sibling(inspect).map(|s| vec![insert_at(tree.end(s), ",")]).unwrap_or_default()
                    });
                }
                _ => {}
            }
        } else if let Some(comma) = trailing_comma {
            emit_with_fix(ctx, node, tree.start(comma), format!("Unnecessary trailing comma before \"{inspect_text}\""), || {
                vec![remove(tree, comma)]
            });
        }
    }
}

/// `isMultiline()`.
fn is_multiline(tree: &SyntaxTree, node: NodeId) -> bool {
    if tree.kind(node) == VALUE_ARGUMENT_LIST {
        tree.find_child(node, VALUE_ARGUMENT)
            .is_some_and(|arg| tree.next_sibling_matching(arg, |s| tree.is_white_space_with_newline(s)).is_some())
    } else {
        tree.text_contains(node, '\n')
    }
}

/// `findPreviousTrailingCommaNodeOrNull()`.
fn previous_trailing_comma(tree: &SyntaxTree, leaf: NodeId) -> Option<NodeId> {
    let code_leaf = if tree.is_code(leaf) { Some(leaf) } else { tree.kt_prev_code_leaf(leaf) };
    code_leaf.filter(|c| tree.kind(*c) == COMMA)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TrailingCommaOnCallSiteRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "TrailingCommaOnCallSite";

/// Given property allow trailing comma on call site is not set then remove trailing commas
#[test]
fn given_property_allow_trailing_comma_on_call_site_is_not_set_then_remove_trailing_commas() {
    let code = r#"val foo1 = listOf("a", "b",)

val foo2 = Pair(1, 2,)

val foo3: List<String,> = emptyList()

val foo4 = Array(2) { 42 }
val bar4 = foo4[1,]

annotation class Foo5(val params: IntArray)
@Foo5([1, 2,])
val foo5: Int = 0"#;
    let formattedcode = r#"val foo1 = listOf("a", "b")

val foo2 = Pair(1, 2)

val foo3: List<String> = emptyList()

val foo4 = Array(2) { 42 }
val bar4 = foo4[1]

annotation class Foo5(val params: IntArray)
@Foo5([1, 2])
val foo5: Int = 0"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 27, "Unnecessary trailing comma before \")\""),
        (3, 21, "Unnecessary trailing comma before \")\""),
        (5, 22, "Unnecessary trailing comma before \">\""),
        (8, 18, "Unnecessary trailing comma before \"]\""),
        (11, 12, "Unnecessary trailing comma before \"]\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on call site then remove it from an argument list when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_call_site_then_remove_it_from_an_argument() {
    let code = r#"val list1 = listOf("a", "b",)
val list2 = listOf(
    "a",
    "b", // The comma before the comment should be removed without removing the comment itself
)
val list3 = listOf(
    "a",
    "b", /* The comma before the comment should be removed without removing the comment itself */
)"#;
    let formattedcode = r#"val list1 = listOf("a", "b")
val list2 = listOf(
    "a",
    "b" // The comma before the comment should be removed without removing the comment itself
)
val list3 = listOf(
    "a",
    "b" /* The comma before the comment should be removed without removing the comment itself */
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "false");
    t.assert_violations(&[
        (1, 28, "Unnecessary trailing comma before \")\""),
        (4, 8, "Unnecessary trailing comma before \")\""),
        (8, 8, "Unnecessary trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on call site then add it to the argument list when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_call_site_then_add_it_to_the_argument_list_wh() {
    let code = r#"val list1 = listOf("a", "b")
val list2 = listOf(
    "a",
    "b" // The comma should be inserted before the comment
)
val list3 = listOf(
    "a",
    "b" /* The comma should be inserted before the comment */
)"#;
    let formattedcode = r#"val list1 = listOf("a", "b")
val list2 = listOf(
    "a",
    "b", // The comma should be inserted before the comment
)
val list3 = listOf(
    "a",
    "b", /* The comma should be inserted before the comment */
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[
        (4, 8, "Missing trailing comma before \")\""),
        (8, 8, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on call site then remove it from the type argument list when present
#[test]
#[ignore = "autocorrect expectation includes changes by other rules"]
fn given_that_the_trailing_comma_is_not_allowed_on_call_site_then_remove_it_from_the_type_arg() {
    let code = r#"val list1: List<String,> = emptyList()
val list2: List<
    String, // The comma before the comment should be removed without removing the comment itself
> = emptyList()
val list3: List<
    String, /* The comma before the comment should be removed without removing the comment itself */
    > = emptyList()"#;
    let formattedcode = r#"val list1: List<String> = emptyList()
val list2: List<
    String // The comma before the comment should be removed without removing the comment itself
> = emptyList()
val list3: List<
    String /* The comma before the comment should be removed without removing the comment itself */
> = emptyList()"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "false");
    t.assert_violations(&[
        (1, 23, "Unnecessary trailing comma before \">\""),
        (3, 11, "Unnecessary trailing comma before \">\""),
        (6, 11, "Unnecessary trailing comma before \">\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on call site then add it to the type argument list when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_call_site_then_add_it_to_the_type_argument_li() {
    let code = r#"val list1: List<String> = emptyList()
val list2: List<
    String // The comma should be inserted before the comment
> = emptyList()
val list3: List<
    String /* The comma should be inserted before the comment */
> = emptyList()"#;
    let formattedcode = r#"val list1: List<String> = emptyList()
val list2: List<
    String, // The comma should be inserted before the comment
> = emptyList()
val list3: List<
    String, /* The comma should be inserted before the comment */
> = emptyList()"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[
        (3, 11, "Missing trailing comma before \">\""),
        (6, 11, "Missing trailing comma before \">\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on call site then remove it from the array index when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_call_site_then_remove_it_from_the_array_in() {
    let code = r#"val foo = Array(2) { 42 }
val bar1 = foo[1,]
val bar2 = foo[
    1, // The comma before the comment should be removed without removing the comment itself
]
val bar3 = foo[
    1, /* The comma before the comment should be removed without removing the comment itself */
]"#;
    let formattedcode = r#"val foo = Array(2) { 42 }
val bar1 = foo[1]
val bar2 = foo[
    1 // The comma before the comment should be removed without removing the comment itself
]
val bar3 = foo[
    1 /* The comma before the comment should be removed without removing the comment itself */
]"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "false");
    t.assert_violations(&[
        (2, 17, "Unnecessary trailing comma before \"]\""),
        (4, 6, "Unnecessary trailing comma before \"]\""),
        (7, 6, "Unnecessary trailing comma before \"]\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on call site then add it to the array index when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_call_site_then_add_it_to_the_array_index_when() {
    let code = r#"val foo = Array(2) { 42 }
val bar1 = foo[1]
val bar2 = foo[
    1 // The comma should be inserted before the comment
]
val bar3 = foo[
    1 /* The comma should be inserted before the comment */
]"#;
    let formattedcode = r#"val foo = Array(2) { 42 }
val bar1 = foo[1]
val bar2 = foo[
    1, // The comma should be inserted before the comment
]
val bar3 = foo[
    1, /* The comma should be inserted before the comment */
]"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[
        (4, 6, "Missing trailing comma before \"]\""),
        (7, 6, "Missing trailing comma before \"]\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on call site then remove it from the collection literal when present
#[test]
#[ignore = "autocorrect expectation includes changes by other rules"]
fn given_that_the_trailing_comma_is_not_allowed_on_call_site_then_remove_it_from_the_collecti() {
    let code = r#"annotation class Annotation(val params: IntArray)

@Annotation([1, 2,])
val foo1: Int = 0

@Annotation([
    1,
    2, // The comma before the comment should be removed without removing the comment itself
])
val foo2: Int = 0

@Annotation([
    1,
    2, /* The comma before the comment should be removed without removing the comment itself */
])
val foo3: Int = 0"#;
    let formattedcode = r#"annotation class Annotation(val params: IntArray)

@Annotation([1, 2])
val foo1: Int = 0

@Annotation(
    [
        1,
        2 // The comma before the comment should be removed without removing the comment itself
    ]
)
val foo2: Int = 0

@Annotation(
    [
        1,
        2 /* The comma before the comment should be removed without removing the comment itself */
    ]
)
val foo3: Int = 0"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "false");
    t.assert_violations(&[
        (3, 18, "Unnecessary trailing comma before \"]\""),
        (8, 6, "Unnecessary trailing comma before \"]\""),
        (14, 6, "Unnecessary trailing comma before \"]\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on call site then add it to the collection literal when missing
#[test]
#[ignore = "autocorrect expectation includes changes by other rules"]
fn given_that_the_trailing_comma_is_required_on_call_site_then_add_it_to_the_collection_liter() {
    let code = r#"annotation class Annotation(val params: IntArray)

@Annotation([1, 2])
val foo1: Int = 0

@Annotation([
    1,
    2 // The comma should be inserted before the comment
])
val foo2: Int = 0

@Annotation([
    1,
    2 /* The comma should be inserted before the comment */
])
val foo3: Int = 0

@Annotation(
    [
        1,
        2 /* The comma should be inserted before the comment */
    ],
    [
        3,
        4 /* The comma should be inserted before the comment */
    ]
)
val foo4: Int = 0"#;
    let formattedcode = r#"annotation class Annotation(val params: IntArray)

@Annotation([1, 2])
val foo1: Int = 0

@Annotation(
    [
        1,
        2, // The comma should be inserted before the comment
    ],
)
val foo2: Int = 0

@Annotation(
    [
        1,
        2, /* The comma should be inserted before the comment */
    ],
)
val foo3: Int = 0

@Annotation(
    [
        1,
        2, /* The comma should be inserted before the comment */
    ],
    [
        3,
        4, /* The comma should be inserted before the comment */
    ],
)
val foo4: Int = 0"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[
        (8, 6, "Missing trailing comma before \"]\""),
        (14, 6, "Missing trailing comma before \"]\""),
        (21, 10, "Missing trailing comma before \"]\""),
        (25, 10, "Missing trailing comma before \"]\""),
        (26, 6, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that a trailing comma is required on call site then still it should not be added to the setter
#[test]
fn given_that_a_trailing_comma_is_required_on_call_site_then_still_it_should_not_be_added_to() {
    let code = r#"class Test {
    var foo = Bar()
        set(value) {
        }
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_no_violations();
}

/// 1297 - Given that the trailing comma is required on call site the a trailing comma to collection literal when missing
#[test]
fn t_1297_given_that_the_trailing_comma_is_required_on_call_site_the_a_trailing_comma_to_coll() {
    let code = r#"annotation class FooBar(
    val foo1: Array<String> = [],
    val foo2: Array<String> = [],
    val bar1: String = ""
)

@FooBar(
    foo1 = [
        "foo-1" // Add trailing comma as the argument value list foo1 is a multiline statement
    ],
    foo2 = ["foo-2"], // Do not add trailing comma in the array as the argument value list foo2 is a single line statement
    bar1 = "bar-1" // Add trailing comma as the outer argument value list of the annotation is a multiline statement
)
val fooBar = null"#;
    let formattedcode = r#"annotation class FooBar(
    val foo1: Array<String> = [],
    val foo2: Array<String> = [],
    val bar1: String = ""
)

@FooBar(
    foo1 = [
        "foo-1", // Add trailing comma as the argument value list foo1 is a multiline statement
    ],
    foo2 = ["foo-2"], // Do not add trailing comma in the array as the argument value list foo2 is a single line statement
    bar1 = "bar-1", // Add trailing comma as the outer argument value list of the annotation is a multiline statement
)
val fooBar = null"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[
        (9, 16, "Missing trailing comma before \"]\""),
        (12, 19, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1379 - Given that a trailing comma is required on call site then add trailing comma after array in annotation when missing
#[test]
fn issue_1379_given_that_a_trailing_comma_is_required_on_call_site_then_add_trailing_comma_af() {
    let code = r#"import kotlin.reflect.KClass

@Foo(
    values = [
        Foo::class,
        Foo::class
    ]
)
annotation class Foo(val values: Array<KClass<*>>)"#;
    let formattedcode = r#"import kotlin.reflect.KClass

@Foo(
    values = [
        Foo::class,
        Foo::class,
    ],
)
annotation class Foo(val values: Array<KClass<*>>)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[
        (6, 19, "Missing trailing comma before \"]\""),
        (7, 6, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1602 - Given that an empty argument list with a comment, dot add a trailing comma
#[test]
fn issue_1602_given_that_an_empty_argument_list_with_a_comment_dot_add_a_trailing_comma() {
    let code = r#"val foo1 = setOf<Int>(
    // some comment
)
val foo2 = setOf<Int>(
)
val foo1 = setOf<Int>()"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_no_violations();
}

/// Issue 1642 - Given a multiline argument > Issue 1642 - Given a single multiline argument then do not add a trailing comma
#[test]
fn issue_1642_given_a_multiline_argument_issue_1642_given_a_single_multiline_argument_then_do() {
    let code = r#"fun main() {
    bar(
        object : Foo {
            override fun foo() {
                "foo"
            }
        },
    )
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_no_violations();
}

/// Issue 1642 - Given a multiline argument > Issue 1642 - Given an argument followed by multiline argument then add a trailing comma
#[test]
fn issue_1642_given_a_multiline_argument_issue_1642_given_an_argument_followed_by_multiline_a() {
    let code = r#"fun main() {
    bar(
        "foo",
        object : Foo {
            override fun foo() {
                TODO("Not yet implemented")
            }
        }
    )
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[(8, 10, "Missing trailing comma before \")\"")]);
}

/// Issue 1642 - Given a multiline argument > Issue 1642 - Given a multiline argument followed by another argument then add a trailing comma
#[test]
fn issue_1642_given_a_multiline_argument_issue_1642_given_a_multiline_argument_followed_by_an() {
    let code = r#"fun main() {
    bar(
        object : Foo {
            override fun foo() {
                TODO("Not yet implemented")
            }
        },
        "foo"
    )
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[(8, 14, "Missing trailing comma before \")\"")]);
}

/// Issue 1676 - Given a trailing comma followed by a kdoc then do no add another trailing comma
#[test]
fn issue_1676_given_a_trailing_comma_followed_by_a_kdoc_then_do_no_add_another_trailing_comma() {
    let code = r#"val foo1 = setOf(
    1, /** Comment */
)
val foo1 = setOf(
    2,
    /** Comment */
)
val foo3 = setOf(
    3,
    /**
     * Comment
     */
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_no_violations();
}

/// Given a function call with a list parameter then add the trailing comma after the PsiElement representing the list
#[test]
fn given_a_function_call_with_a_list_parameter_then_add_the_trailing_comma_after_the_psieleme() {
    let code = r#"val foo = foo(
    listOf(
        "bar",
    )
)"#;
    let formattedcode = r#"val foo = foo(
    listOf(
        "bar",
    ),
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnCallSite", "true");
    t.assert_violations(&[(4, 6, "Missing trailing comma before \")\"")]);
    t.assert_formatted(formattedcode);
}

}

#[cfg(test)]
mod wrapper_defaults {
    //! detekt wrapper defaults: `useTrailingCommaOnCallSite` is true, false for `android_studio`.
    use crate::rules::ktlint::test_support::lint;

    const CODE: &str = "val x = foo(\n    1,\n    2\n)\n";

    #[test]
    fn default_requires_trailing_comma() {
        lint("TrailingCommaOnCallSite", CODE).code_style("intellij_idea").assert_violations(&[(3, 6, "Missing trailing comma before \")\"")]);
    }

    #[test]
    fn android_studio_forbids_trailing_comma() {
        lint("TrailingCommaOnCallSite", CODE).code_style("android_studio").assert_no_violations();
    }
}
