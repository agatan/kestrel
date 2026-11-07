//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TrailingCommaOnDeclarationSiteRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper TrailingCommaOnDeclarationSite.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{bool_with_android_variant, emit_with_fix, insert_at, remove, replace, upsert_whitespace_after, RULE_SET};
use crate::rule::Edit;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TrailingCommaOnDeclarationSite",
            rule_set: RULE_SET,
            description: "Rule to mandate/forbid trailing commas at declaration sites",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(TrailingCommaOnDeclarationSite { meta: meta.clone(), allow_trailing_comma: bool_with_android_variant(config, "useTrailingCommaOnDeclarationSite", true, false) }),
    }
}

struct TrailingCommaOnDeclarationSite {
    meta: RuleMeta,
    /// `TRAILING_COMMA_ON_DECLARATION_SITE_PROPERTY`.
    allow_trailing_comma: bool,
}

impl Rule for TrailingCommaOnDeclarationSite {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(CLASS) {
            self.visit_class(ctx, node);
        }
        for &node in ctx.nodes(DESTRUCTURING_DECLARATION) {
            if let Some(inspect) = tree.children(node).filter(|c| tree.kind(*c) == RPAR).last() {
                self.report(ctx, node, inspect, self.allow_trailing_comma);
            }
        }
        for &node in ctx.nodes(FUNCTION_LITERAL) {
            // A lambda without an arrow has no parameters and hence no commas.
            if let Some(inspect) = tree.children(node).filter(|c| tree.kind(*c) == ARROW).last() {
                self.report(ctx, node, inspect, self.allow_trailing_comma);
            }
        }
        for &node in ctx.nodes(TYPE_PARAMETER_LIST) {
            if let Some(inspect) = tree.find_child(node, GT) {
                self.report(ctx, node, inspect, self.allow_trailing_comma);
            }
        }
        for &node in ctx.nodes(VALUE_PARAMETER_LIST) {
            if tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL) {
                continue;
            }
            if let Some(inspect) = tree.children(node).filter(|c| tree.kind(*c) == RPAR).last() {
                self.report(ctx, node, inspect, self.allow_trailing_comma);
            }
        }
        for &node in ctx.nodes(WHEN_ENTRY) {
            // `psi.isElse || when.leftParenthesis == null`
            if tree.find_child(node, ELSE_KEYWORD).is_some() {
                continue;
            }
            if !tree.parent(node).is_some_and(|w| tree.find_child(w, LPAR).is_some()) {
                continue;
            }
            if let Some(inspect) = tree.find_child(node, ARROW) {
                self.report(ctx, node, inspect, self.allow_trailing_comma);
            }
        }
    }
}

impl TrailingCommaOnDeclarationSite {
    fn visit_class(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !tree.has_modifier(node, ENUM_KEYWORD) {
            return;
        }
        let Some(body) = tree.find_child(node, CLASS_BODY) else { return };
        let entries: Vec<NodeId> = tree.children(body).filter(|c| tree.kind(*c) == ENUM_ENTRY).collect();
        let Some(&last_entry) = entries.last() else { return };
        // `findNodeAfterLastEnumEntry()`
        let semicolons: Vec<NodeId> = tree.children(last_entry).filter(|c| tree.kind(*c) == SEMICOLON).collect();
        let after = if semicolons.len() == 1 { Some(semicolons[0]) } else { tree.last_child(body) };
        let Some(after) = after else { return };
        if !self.allow_trailing_comma && tree.kind(after) == RBRACE {
            self.report(ctx, node, after, false);
        } else if !(entries.len() >= 2 && tree.no_newline_in_closed_range(entries[entries.len() - 2], last_entry)) {
            self.report(ctx, node, after, self.allow_trailing_comma);
        }
    }

    /// `reportAndCorrectTrailingCommaNodeBefore`.
    fn report(&self, ctx: &mut FileContext<'_>, node: NodeId, inspect: NodeId, allowed: bool) {
        let tree = ctx.tree;
        let trailing_comma = tree.kt_prev_leaf(inspect).and_then(|p| previous_trailing_comma(tree, p));
        let inspect_text = tree.node_text(inspect);
        let has_guard = tree.kind(node) == WHEN_ENTRY && tree.find_child(node, WHEN_ENTRY_GUARD).is_some();
        if has_guard {
            return;
        }
        if is_multiline(tree, node) {
            match trailing_comma {
                Some(comma) if allowed => {
                    let Some(entry) = tree.parent(inspect).filter(|p| tree.kind(*p) == WHEN_ENTRY) else { return };
                    let Some(before_arrow) = tree.find_child(entry, ARROW).and_then(|a| tree.kt_prev_leaf(a)) else { return };
                    if !tree.is_white_space_with_newline(before_arrow) {
                        emit_with_fix(
                            ctx,
                            node,
                            tree.start(comma),
                            format!("Expected a newline between the trailing comma and  \"{inspect_text}\""),
                            || vec![upsert_whitespace_after(tree, before_arrow, tree.kt_indent(entry))],
                        );
                    }
                }
                Some(comma) => {
                    emit_with_fix(ctx, node, tree.start(comma), format!("Unnecessary trailing comma before \"{inspect_text}\""), || {
                        vec![remove(tree, comma)]
                    });
                }
                None if allowed => {
                    let leaf_before_arrow = matches!(tree.kind(node), WHEN_ENTRY | FUNCTION_LITERAL)
                        .then(|| tree.find_child(node, ARROW).and_then(|a| tree.kt_prev_leaf(a)))
                        .flatten();
                    let add_newline = leaf_before_arrow.is_some_and(|l| !tree.is_white_space_with_newline(l));
                    let Some(prev) = tree.kt_prev_code_leaf(inspect) else { return };
                    let message = if add_newline {
                        format!("Missing trailing comma and newline before \"{inspect_text}\"")
                    } else {
                        format!("Missing trailing comma before \"{inspect_text}\"")
                    };
                    emit_with_fix(ctx, node, tree.end(prev), message, || {
                        let mut edits: Vec<Edit> = Vec::new();
                        let in_enum_entry = tree.parent(inspect).is_some_and(|p| tree.kind(p) == ENUM_ENTRY);
                        if in_enum_entry {
                            // `,` replaces the `;` of the last entry, which moves to its own line.
                            let parent_indent = tree
                                .parent(prev)
                                .and_then(|p| tree.kt_prev_leaf(p))
                                .filter(|l| tree.is_white_space(*l))
                                .map(|l| tree.node_text(l).to_owned())
                                .unwrap_or_else(|| tree.kt_indent(prev));
                            // The comma replaces the `;`, which is re-added at the end of the entry.
                            edits.push(replace(tree, inspect, ","));
                            if let Some(entry) = tree.parent(inspect) {
                                edits.push(insert_at(tree.end(entry), format!("{parent_indent};")));
                            }
                        } else {
                            edits.push(insert_at(tree.end(prev), ","));
                        }
                        if add_newline {
                            let indent = tree.parent(prev).map(|p| tree.kt_indent(p)).unwrap_or_else(|| "\n".to_owned());
                            match leaf_before_arrow {
                                Some(l) if tree.is_white_space(l) => edits.push(replace(tree, l, indent)),
                                _ => edits.push(insert_at(tree.end(prev), indent)),
                            }
                        }
                        edits
                    });
                }
                None => {}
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
    if tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL) {
        return tree.parent(node).is_some_and(|p| is_multiline(tree, p));
    }
    match tree.kind(node) {
        FUNCTION_LITERAL => match (tree.find_child(node, VALUE_PARAMETER_LIST), tree.find_child(node, ARROW)) {
            (Some(params), Some(arrow)) => tree.has_newline_in_closed_range(params, arrow),
            _ => false,
        },
        WHEN_ENTRY => match (tree.first_child(node), tree.find_child(node, ARROW)) {
            (Some(first), Some(arrow)) => tree.has_newline_in_closed_range(first, arrow),
            _ => false,
        },
        DESTRUCTURING_DECLARATION => match (tree.find_child(node, LPAR), tree.find_child(node, RPAR)) {
            (Some(l), Some(r)) => tree.has_newline_in_closed_range(l, r),
            _ => false,
        },
        VALUE_PARAMETER_LIST if tree.find_child(node, VALUE_PARAMETER).is_none() => false,
        _ => tree.text_contains(node, '\n'),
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
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/TrailingCommaOnDeclarationSiteRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "TrailingCommaOnDeclarationSite";

/// Given property allow trailing comma on declaration site is not set then remove trailing commas
#[test]
fn given_property_allow_trailing_comma_on_declaration_site_is_not_set_then_remove_trailing_co() {
    let code = r#"data class Foo1(val bar: Int,)

class Foo2<A, B,> {}

fun foo3(bar: Int): String = when(bar) {
    1, 2, -> "a"
    else -> "b"
}

fun foo4() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y,) = bar()
}

val foo5: (Int, Int,) -> Int = 42

val foo6: (Int, Int,) -> Int = { foo, bar, -> foo * bar }"#;
    let formattedcode = r#"data class Foo1(val bar: Int)

class Foo2<A, B> {}

fun foo3(bar: Int): String = when(bar) {
    1, 2 -> "a"
    else -> "b"
}

fun foo4() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y) = bar()
}

val foo5: (Int, Int) -> Int = 42

val foo6: (Int, Int) -> Int = { foo, bar -> foo * bar }"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 29, "Unnecessary trailing comma before \")\""),
        (3, 16, "Unnecessary trailing comma before \">\""),
        (6, 9, "Unnecessary trailing comma before \"->\""),
        (13, 14, "Unnecessary trailing comma before \")\""),
        (16, 20, "Unnecessary trailing comma before \")\""),
        (18, 20, "Unnecessary trailing comma before \")\""),
        (18, 42, "Unnecessary trailing comma before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on declaration site then remove it from an parameter list when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_declaration_site_then_remove_it_from_an_pa() {
    let code = r#"data class Foo1(val bar: Int,)
data class Foo2(
    val bar: Int, // The comma before the comment should be removed without removing the comment itself
)
data class Foo3(
    val bar: Int, /* The comma before the comment should be removed without removing the comment itself */
)"#;
    let formattedcode = r#"data class Foo1(val bar: Int)
data class Foo2(
    val bar: Int // The comma before the comment should be removed without removing the comment itself
)
data class Foo3(
    val bar: Int /* The comma before the comment should be removed without removing the comment itself */
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[
        (1, 29, "Unnecessary trailing comma before \")\""),
        (3, 17, "Unnecessary trailing comma before \")\""),
        (6, 17, "Unnecessary trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on declaration site then add it to the parameter list when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_declaration_site_then_add_it_to_the_parameter() {
    let code = r#"data class Foo1(val bar: Int)
data class Foo2(
    val bar: Int // The comma should be inserted before the comment
)
data class Foo3(
    val bar: Int /* The comma should be inserted before the comment */
)"#;
    let formattedcode = r#"data class Foo1(val bar: Int)
data class Foo2(
    val bar: Int, // The comma should be inserted before the comment
)
data class Foo3(
    val bar: Int, /* The comma should be inserted before the comment */
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (3, 17, "Missing trailing comma before \")\""),
        (6, 17, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on declaration site then remove it from an type parameter list when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_declaration_site_then_remove_it_from_an_ty() {
    let code = r#"class Foo1<A, B,> {}
class Foo2<
    A,
    B, // The comma before the comment should be removed without removing the comment itself
> {}
class Foo3<
    A,
    B, /* The comma before the comment should be removed without removing the comment itself */
> {}"#;
    let formattedcode = r#"class Foo1<A, B> {}
class Foo2<
    A,
    B // The comma before the comment should be removed without removing the comment itself
> {}
class Foo3<
    A,
    B /* The comma before the comment should be removed without removing the comment itself */
> {}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[
        (1, 16, "Unnecessary trailing comma before \">\""),
        (4, 6, "Unnecessary trailing comma before \">\""),
        (8, 6, "Unnecessary trailing comma before \">\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on declaration site then add it to the type parameter list when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_declaration_site_then_add_it_to_the_type_para() {
    let code = r#"class Foo1<A, B> {}
class Foo2<
    A,
    B // The comma should be inserted before the comment
> {}
class Foo3<
    A,
    B /* The comma should be inserted before the comment */
> {}"#;
    let formattedcode = r#"class Foo1<A, B> {}
class Foo2<
    A,
    B, // The comma should be inserted before the comment
> {}
class Foo3<
    A,
    B, /* The comma should be inserted before the comment */
> {}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (4, 6, "Missing trailing comma before \">\""),
        (8, 6, "Missing trailing comma before \">\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on declaration site then remove it from when-condition when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_declaration_site_then_remove_it_from_when() {
    let code = r#"fun foo(bar: Int): String = when(bar) {
    1, 2, -> "a"
    3, 4, // The comma before the comment should be removed without removing the comment itself
    -> "a"
    5,
    6, /* The comma before the comment should be removed without removing the comment itself */
    -> "a"
    else -> "b"
}"#;
    let formattedcode = r#"fun foo(bar: Int): String = when(bar) {
    1, 2 -> "a"
    3, 4 // The comma before the comment should be removed without removing the comment itself
    -> "a"
    5,
    6 /* The comma before the comment should be removed without removing the comment itself */
    -> "a"
    else -> "b"
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[
        (2, 9, "Unnecessary trailing comma before \"->\""),
        (3, 9, "Unnecessary trailing comma before \"->\""),
        (6, 6, "Unnecessary trailing comma before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on declaration site then add it to the when-condition when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_declaration_site_then_add_it_to_the_when_cond() {
    let code = r#"fun foo(bar: Int): String = when(bar) {
    1, 2 -> "a"
    3, 4 // The comma should be inserted before the comment
    -> "a"
    5,
    6 /* The comma should be inserted before the comment */
    -> "a"
    else -> "b"
}"#;
    let formattedcode = r#"fun foo(bar: Int): String = when(bar) {
    1, 2 -> "a"
    3, 4, // The comma should be inserted before the comment
    -> "a"
    5,
    6, /* The comma should be inserted before the comment */
    -> "a"
    else -> "b"
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (3, 9, "Missing trailing comma before \"->\""),
        (6, 6, "Missing trailing comma before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1519 - Given a when entry which is not a simple value but a dot qualified expression and that the trailing comma is required on declaration site then add it when missing
#[test]
fn issue_1519_given_a_when_entry_which_is_not_a_simple_value_but_a_dot_qualified_expression_a() {
    let code = r#"fun foo(bar: Any): String = when(bar) {
    bar.foobar1(), bar.foobar2() -> "a"
    bar.foobar3(), bar.foobar4() // The comma should be inserted before the comment
    -> "a"
    bar.foobar5(),
    bar.foobar6() /* The comma should be inserted before the comment */
    -> "a"
    else -> "b"
}"#;
    let formattedcode = r#"fun foo(bar: Any): String = when(bar) {
    bar.foobar1(), bar.foobar2() -> "a"
    bar.foobar3(), bar.foobar4(), // The comma should be inserted before the comment
    -> "a"
    bar.foobar5(),
    bar.foobar6(), /* The comma should be inserted before the comment */
    -> "a"
    else -> "b"
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (3, 33, "Missing trailing comma before \"->\""),
        (6, 18, "Missing trailing comma before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on declaration site and that the trailing comma exists but is not followed by a newline then add the newline before the arrow
#[test]
fn given_that_the_trailing_comma_is_required_on_declaration_site_and_that_the_trailing_comma() {
    let code = r#"fun foo(bar: Any): String = when(bar) {
    1,
    2,-> {
        "a"
    }
    3,
    4,-> {
        "b"
    }
    5,
    6 /* some comment */,-> {
        "c"
    }
    else -> {
        "d"
    }
}"#;
    let formattedcode = r#"fun foo(bar: Any): String = when(bar) {
    1,
    2,
    -> {
        "a"
    }
    3,
    4,
    -> {
        "b"
    }
    5,
    6 /* some comment */,
    -> {
        "c"
    }
    else -> {
        "d"
    }
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (3, 6, "Expected a newline between the trailing comma and  \"->\""),
        (7, 6, "Expected a newline between the trailing comma and  \"->\""),
        (11, 25, "Expected a newline between the trailing comma and  \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on declaration site then remove it from the destructuring declaration when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_declaration_site_then_remove_it_from_the_d() {
    let code = r#"fun foo() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y,) = bar()
    val (
        x,
        y, // The comma before the comment should be removed without removing the comment itself
    ) = bar()
    val (
        x,
        y, /* The comma before the comment should be removed without removing the comment itself */
    ) = bar()
}"#;
    let formattedcode = r#"fun foo() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y) = bar()
    val (
        x,
        y // The comma before the comment should be removed without removing the comment itself
    ) = bar()
    val (
        x,
        y /* The comma before the comment should be removed without removing the comment itself */
    ) = bar()
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[
        (4, 14, "Unnecessary trailing comma before \")\""),
        (7, 10, "Unnecessary trailing comma before \")\""),
        (11, 10, "Unnecessary trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on declaration site then add it to the destructuring declaration when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_declaration_site_then_add_it_to_the_destructu() {
    let code = r#"fun foo() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y) = bar()
    val (
        x,
        y // The comma should be inserted before the comment
    ) = bar()
    val (
        x,
        y /* The comma should be inserted before the comment */
    ) = bar()
}"#;
    let formattedcode = r#"fun foo() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y) = bar()
    val (
        x,
        y, // The comma should be inserted before the comment
    ) = bar()
    val (
        x,
        y, /* The comma should be inserted before the comment */
    ) = bar()
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (7, 10, "Missing trailing comma before \")\""),
        (11, 10, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is not allowed on declaration site then remove it from the function literal when present
#[test]
fn given_that_the_trailing_comma_is_not_allowed_on_declaration_site_then_remove_it_from_the_f() {
    let code = r#"val fooBar1: (Int, Int) -> Int = { foo, bar, -> foo * bar }
val fooBar2: (Int, Int) -> Int = {
    foo,
    bar, // The comma before the comment should be removed without removing the comment itself
    ->
    foo * bar
}
val fooBar3: (Int, Int) -> Int = {
    foo,
    bar, /* The comma before the comment should be removed without removing the comment itself */
    ->
    foo * bar
}"#;
    let formattedcode = r#"val fooBar1: (Int, Int) -> Int = { foo, bar -> foo * bar }
val fooBar2: (Int, Int) -> Int = {
    foo,
    bar // The comma before the comment should be removed without removing the comment itself
    ->
    foo * bar
}
val fooBar3: (Int, Int) -> Int = {
    foo,
    bar /* The comma before the comment should be removed without removing the comment itself */
    ->
    foo * bar
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[
        (1, 44, "Unnecessary trailing comma before \"->\""),
        (4, 8, "Unnecessary trailing comma before \"->\""),
        (10, 8, "Unnecessary trailing comma before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that the trailing comma is required on declaration site then add it to function literal when missing
#[test]
fn given_that_the_trailing_comma_is_required_on_declaration_site_then_add_it_to_function_lite() {
    let code = r#"val fooBar1: (Int, Int) -> Int = { foo, bar -> foo * bar }
val fooBar2: (Int, Int) -> Int = {
    foo,
    bar // The comma should be inserted before the comment
    ->
    foo * bar
}
val fooBar3: (Int, Int) -> Int = {
    foo,
    bar /* The comma should be inserted before the comment */
    ->
    foo * bar
}"#;
    let formattedcode = r#"val fooBar1: (Int, Int) -> Int = { foo, bar -> foo * bar }
val fooBar2: (Int, Int) -> Int = {
    foo,
    bar, // The comma should be inserted before the comment
    ->
    foo * bar
}
val fooBar3: (Int, Int) -> Int = {
    foo,
    bar, /* The comma should be inserted before the comment */
    ->
    foo * bar
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (4, 8, "Missing trailing comma before \"->\""),
        (10, 8, "Missing trailing comma before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that a trailing comma is required on declaration site then add it to function declaration
#[test]
fn given_that_a_trailing_comma_is_required_on_declaration_site_then_add_it_to_function_declar() {
    let code = r#"fun test(
    x: Int,
    y: Int,
    block: (Int, Int) -> Int
): (
    Int, Int
) -> Int = { foo, bar ->
    block(foo, bar)
}"#;
    let formattedcode = r#"fun test(
    x: Int,
    y: Int,
    block: (Int, Int) -> Int,
): (
    Int, Int,
) -> Int = { foo, bar ->
    block(foo, bar)
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (4, 29, "Missing trailing comma before \")\""),
        (6, 13, "Missing trailing comma before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that a trailing comma is required on declaration site then still it should not be added to the setter
#[test]
fn given_that_a_trailing_comma_is_required_on_declaration_site_then_still_it_should_not_be_ad() {
    let code = r#"class Test {
    var foo = Bar()
        set(value) {
        }
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_no_violations();
}

/// Issue 1312 - Given that a trailing comma is required on declaration site and multiple elements then force lambda arrow to next line
#[test]
fn issue_1312_given_that_a_trailing_comma_is_required_on_declaration_site_and_multiple_elemen() {
    let code = r#"fun foo(bar: Int): String = when(bar) {
    1, 2 -> "a"
    3,
    4 -> "b"
    5,
    6-> "c"
    else -> "d"
}"#;
    let formattedcode = r#"fun foo(bar: Int): String = when(bar) {
    1, 2 -> "a"
    3,
    4,
    -> "b"
    5,
    6,
    -> "c"
    else -> "d"
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[
        (4, 6, "Missing trailing comma and newline before \"->\""),
        (6, 6, "Missing trailing comma and newline before \"->\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given that a trailing comma is required on declaration site and unused imports do not affect each other
#[test]
fn given_that_a_trailing_comma_is_required_on_declaration_site_and_unused_imports_do_not_affe() {
    let code = r#"package com.pinterest.ktlint
import com.pinterest.ktlint.enum.Enum
import com.pinterest.ktlint.enum.EnumThree
import com.pinterest.ktlint.enum.EnumTwo
data class TrailingCommaTest(
    val foo: String,
    val bar: Enum,
    val bar2: EnumTwo,
    val bar3: EnumThree
)"#;
    let formattedcode = r#"package com.pinterest.ktlint
import com.pinterest.ktlint.enum.Enum
import com.pinterest.ktlint.enum.EnumThree
import com.pinterest.ktlint.enum.EnumTwo
data class TrailingCommaTest(
    val foo: String,
    val bar: Enum,
    val bar2: EnumTwo,
    val bar3: EnumThree,
)"#;
    // The NoUnusedImports interaction of the ktlint test is not applicable (single rule).
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(9, 24, "Missing trailing comma before \")\"")]);
}

/// Given that a trailing comma is is not allowed then remove comma after last enum member
#[test]
fn given_that_a_trailing_comma_is_is_not_allowed_then_remove_comma_after_last_enum_member() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE,
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[(3, 13, "Unnecessary trailing comma before \"}\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a trailing comma is not allowed then it is removed for enums terminated with semicolon
#[test]
fn given_that_a_trailing_comma_is_not_allowed_then_it_is_removed_for_enums_terminated_with_se() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE,
    ;
    fun print() = name()
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE
    ;
    fun print() = name()
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[(3, 13, "Unnecessary trailing comma before \";\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a trailing comma is not allowed then remove it for enums where last two entries are on same line and followed by trailing comma
#[test]
fn given_that_a_trailing_comma_is_not_allowed_then_remove_it_for_enums_where_last_two_entries() {
    let code = r#"enum class Shape {
    SQUARE, TRIANGLE,
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE, TRIANGLE
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "false");
    t.assert_violations(&[(2, 21, "Unnecessary trailing comma before \"}\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a required trailing comma is missing > Given that last two enumeration entries are on same line, do not add a trailing comma
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_that_last_two_enumeration_entries_ar() {
    let code = r#"enum class Shape {
    SQUARE, TRIANGLE
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_no_violations();
}

/// Given that a required trailing comma is missing > Issue 1605 - Given that an empty parameter list with a comment, dot add a trailing comma
#[test]
fn given_that_a_required_trailing_comma_is_missing_issue_1605_given_that_an_empty_parameter_l() {
    let code = r#"class Test(
    // comment
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_no_violations();
}

/// Given that a required trailing comma is missing > Given an enum is terminated by a semicolon and EOL comment without a trailing comma, then it is added 
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_an_enum_is_terminated_by_a_semicolon() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE; // EOL Comment should be kept
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE, // EOL Comment should be kept
    ;
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 13, "Missing trailing comma before \";\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a required trailing comma is missing > Given an enum is terminated by a semicolon and block comment, then it is added 
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_an_enum_is_terminated_by_a_semicolon_2() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE; /* block comment should be kept */
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE, /* block comment should be kept */
    ;
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 13, "Missing trailing comma before \";\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a required trailing comma is missing > Given an enum terminated by semicolon without a trailing comma then it is added
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_an_enum_terminated_by_semicolon_with() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE;
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE,
    ;
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 13, "Missing trailing comma before \";\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a required trailing comma is missing > Given an enum without trailing-comma with other declarations following the enum entries then it is added
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_an_enum_without_trailing_comma_with() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE;
    fun print() = name()
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE,
    ;
    fun print() = name()
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 13, "Missing trailing comma before \";\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a required trailing comma is missing > Given that a trailing comma is required then it is added for complicated enums
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_that_a_trailing_comma_is_required_th() {
    let code = r#"interface Printable {
    fun print(): String
}
enum class Shape : Printable {
    Square {
        override fun print() = "■"
    },
    Triangle {
        override fun print() = "▲"
    }
}"#;
    let formattedcode = r#"interface Printable {
    fun print(): String
}
enum class Shape : Printable {
    Square {
        override fun print() = "■"
    },
    Triangle {
        override fun print() = "▲"
    },
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(10, 6, "Missing trailing comma before \"}\"")]);
    t.assert_formatted(formattedcode);
}

/// Given that a required trailing comma is missing > Given that a trailing comma is required then add trailing comma after last enum member
#[test]
fn given_that_a_required_trailing_comma_is_missing_given_that_a_trailing_comma_is_required_th_2() {
    let code = r#"enum class Shape {
    SQUARE,
    TRIANGLE
}"#;
    let formattedcode = r#"enum class Shape {
    SQUARE,
    TRIANGLE,
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 13, "Missing trailing comma before \"}\"")]);
    t.assert_formatted(formattedcode);
}

/// Issue 1609 - Given that a trailing comma is required then add trailing comma after last enum member and indent the semi-colon
#[test]
fn issue_1609_given_that_a_trailing_comma_is_required_then_add_trailing_comma_after_last_enum() {
    let code = r#"enum class SomeEnum1(id: String) {
    FOO("foo"),
    BAR("bar");

    fun doSomething(id: String) {}
}"#;
    let formattedcode = r#"enum class SomeEnum1(id: String) {
    FOO("foo"),
    BAR("bar"),
    ;

    fun doSomething(id: String) {}
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 15, "Missing trailing comma before \";\"")]);
    t.assert_formatted(formattedcode);
}

/// Issue 1676 - Given a trailing comma followed by a kdoc then do no add another trailing comma
#[test]
fn issue_1676_given_a_trailing_comma_followed_by_a_kdoc_then_do_no_add_another_trailing_comma() {
    let code = r#"fun foo(
    val bar: Bar, /** Comment */
)
fun foo(
    val bar: Bar,
    /** Comment */
)
fun foo(
    val bar: Bar,
    /**
     * Comment
     */
)"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_no_violations();
}

/// Issue 1711 - Given an empty enum class then do not throw an exception
#[test]
fn issue_1711_given_an_empty_enum_class_then_do_not_throw_an_exception() {
    let code = r#"enum class Dummy(val type: String) {
    // empty
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_no_violations();
}

/// Given a function literal with a trailing comma in the parameter list and arrow on the next line then do not report a violation
#[test]
fn given_a_function_literal_with_a_trailing_comma_in_the_parameter_list_and_arrow_on_the_next() {
    let code = r#"val foo = {
    string: String,
    int: Int ->
    // do something
}"#;
    let formattedcode = r#"val foo = {
    string: String,
    int: Int,
    ->
    // do something
}"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_violations(&[(3, 13, "Missing trailing comma and newline before \"->\"")]);
    t.assert_formatted(formattedcode);
}

/// Issue 2817 - Given when condition with guard clause
#[test]
fn issue_2817_given_when_condition_with_guard_clause() {
    let code = r#"val x1 =
    when (true) {
        true if foo("a") -> true
        else -> false
    }
val x2 =
    when (true) {
        true if foo(
            "a",
        )
        -> true

        else -> false
    }"#;
    let t = lint(ID, code).prop("useTrailingCommaOnDeclarationSite", "true");
    t.assert_no_violations();
}

}

#[cfg(test)]
mod wrapper_defaults {
    //! detekt wrapper defaults: `useTrailingCommaOnDeclarationSite` is true, false for `android_studio`.
    use crate::rules::ktlint::test_support::lint;

    const CODE: &str = "fun foo(\n    a: Int,\n    b: Int\n) {}\n";

    #[test]
    fn default_requires_trailing_comma() {
        lint("TrailingCommaOnDeclarationSite", CODE).code_style("intellij_idea").assert_violations(&[(3, 11, "Missing trailing comma before \")\"")]);
    }

    #[test]
    fn android_studio_forbids_trailing_comma() {
        lint("TrailingCommaOnDeclarationSite", CODE).code_style("android_studio").assert_no_violations();
    }
}
