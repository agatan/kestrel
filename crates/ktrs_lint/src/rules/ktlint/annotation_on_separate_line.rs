//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/AnnotationRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper AnnotationOnSeparateLine.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{code_style, emit_with_fix, upsert_whitespace_after, upsert_whitespace_before, CodeStyle, IndentConfig, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AnnotationOnSeparateLine",
            rule_set: RULE_SET,
            description: "Multiple annotations should be placed on separate lines.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(AnnotationOnSeparateLine { meta: meta.clone(), code_style: code_style(config), indent_config: IndentConfig::from_config(config) }),
    }
}

struct AnnotationOnSeparateLine {
    meta: RuleMeta,
    code_style: CodeStyle,
    indent_config: IndentConfig,
}

impl Rule for AnnotationOnSeparateLine {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(FILE_ANNOTATION_LIST) {
            self.visit_annotation_list(ctx, node);
            visit_file_annotation_list(ctx, node);
        }
        for kind in [ANNOTATED_EXPRESSION, MODIFIER_LIST] {
            for &node in ctx.nodes(kind) {
                self.visit_annotation_list(ctx, node);
            }
        }
        for &node in ctx.nodes(ANNOTATION) {
            visit_annotation(ctx, node);
        }
        for &node in ctx.nodes(ANNOTATION_ENTRY) {
            if is_preceded_by_other_annotation_entry_on_the_same_line(tree, node) && is_preceded_by_annotation_on_another_line(tree, node) {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(node),
                    "All annotations should either be on a single line or all annotations should be on a separate line",
                    || tree.parent(node).map(|p| vec![upsert_whitespace_before(tree, tree.first_leaf(node), newline_with_indent(tree, p))]).unwrap_or_default(),
                );
            }
        }
        for &node in ctx.nodes(TYPE_ARGUMENT_LIST) {
            let wrap = tree
                .children(node)
                .filter(|c| tree.kind(*c) == TYPE_PROJECTION)
                .filter_map(|p| tree.find_child(p, TYPE_REFERENCE))
                .filter_map(|r| tree.find_child(r, MODIFIER_LIST))
                .any(|m| self.should_wrap_annotations(tree, m));
            if wrap {
                self.wrap_type_argument_list(ctx, node);
            }
        }
    }
}

/// The wrapper sets `ANNOTATIONS_WITH_PARAMETERS_NOT_TO_BE_WRAPPED_PROPERTY` to `""`, which
/// ktlint's `CommaSeparatedListValueParser` turns into `{""}`: not empty and without `*`, so an
/// annotation entry "should be wrapped" exactly when it has a value argument list (no
/// annotation name equals "").
fn is_annotation_entry_with_value_argument_list_that_should_be_wrapped(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.kind(node) == ANNOTATION_ENTRY && tree.find_child(node, VALUE_ARGUMENT_LIST).is_some()
}

/// Previous siblings, closest first (`siblings(forward = false)`).
fn prev_siblings(tree: &SyntaxTree, node: NodeId) -> Vec<NodeId> {
    let Some(parent) = tree.parent(node) else { return Vec::new() };
    let mut v: Vec<NodeId> = tree.children(parent).take_while(|c| *c != node).collect();
    v.reverse();
    v
}

fn next_siblings(tree: &SyntaxTree, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(tree.next_sibling(node), move |n| tree.next_sibling(*n))
}

fn is_preceded_by_other_annotation_entry_on_the_same_line(tree: &SyntaxTree, node: NodeId) -> bool {
    prev_siblings(tree, node).into_iter().take_while(|s| !tree.is_white_space_with_newline(*s)).any(|s| tree.kind(s) == ANNOTATION_ENTRY)
}

fn is_preceded_by_other_annotation_entry_without_parameters_on_the_same_line(tree: &SyntaxTree, node: NodeId) -> bool {
    prev_siblings(tree, node)
        .into_iter()
        .take_while(|s| !tree.is_white_space_with_newline(*s) && !is_annotation_entry_with_value_argument_list_that_should_be_wrapped(tree, *s))
        .any(|s| tree.kind(s) == ANNOTATION_ENTRY && !is_annotation_entry_with_value_argument_list_that_should_be_wrapped(tree, s))
}

fn is_preceded_by_annotation_on_another_line(tree: &SyntaxTree, node: NodeId) -> bool {
    let first = tree.parent(node).and_then(|p| tree.find_child(p, ANNOTATION_ENTRY));
    prev_siblings(tree, node).into_iter().take_while(|s| Some(*s) != first).any(|s| tree.is_white_space_with_newline(s))
}

fn is_last_annotation_entry(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).and_then(|p| tree.children(p).filter(|c| tree.kind(*c) == ANNOTATION_ENTRY).last()) == Some(node)
}

/// `annotationOnSameLineAsClosingParenthesisOfClassParameterList()`.
fn annotation_on_same_line_as_closing_parenthesis_of_class_parameter_list(tree: &SyntaxTree, leaf: NodeId) -> bool {
    tree.parent(leaf).is_some_and(|p| tree.kind(p) == CLASS)
        && tree
            .prev_code_sibling(leaf)
            .filter(|s| tree.kind(*s) == COLON)
            .and_then(|s| tree.kt_prev_code_leaf(s))
            .filter(|l| tree.kind(*l) == RPAR)
            .and_then(|l| tree.kt_prev_leaf(l))
            .is_some_and(|l| tree.is_white_space_with_newline(l))
}

/// `getNewlineWithIndent(modifierListRoot)`.
fn newline_with_indent(tree: &SyntaxTree, root: NodeId) -> String {
    let before = tree.parent(root).and_then(|p| tree.prev_sibling(p)).map(|n| tree.node_text(n)).unwrap_or("");
    let indent = match before.rfind('\n') {
        Some(i) => &before[i + 1..],
        None => before,
    };
    format!("\n{indent}")
}

fn visit_file_annotation_list(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let Some(code_leaf) = tree.kt_next_code_leaf(tree.last_leaf(node)) else { return };
    let whitespace_before = tree.kt_prev_leaf_matching(code_leaf, |l| tree.is_white_space(l));
    if whitespace_before.is_none_or(|w| tree.node_text(w) != "\n\n") {
        emit_with_fix(ctx, node, tree.start(code_leaf), "File annotations should be separated from file contents with a blank line", || {
            vec![upsert_whitespace_before(tree, code_leaf, "\n\n")]
        });
    }
}

fn visit_annotation(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let followed = next_siblings(tree, node).any(|s| tree.kind(s) == ANNOTATION_ENTRY);
    let same_line_as_next = next_siblings(tree, node).take_while(|s| tree.kind(*s) != ANNOTATION_ENTRY).all(|s| !tree.is_white_space_with_newline(s));
    let prev = prev_siblings(tree, node);
    let preceded = prev.iter().any(|s| tree.kind(*s) == ANNOTATION_ENTRY);
    let same_line_as_prev = prev.iter().take_while(|s| tree.kind(**s) != ANNOTATION_ENTRY).all(|s| !tree.is_white_space_with_newline(*s));
    if (followed && same_line_as_next) || (preceded && same_line_as_prev) {
        emit_with_fix(ctx, node, tree.start(node), "@[...] style annotations should be on a separate line from other annotations.", || {
            let Some(parent) = tree.parent(node) else { return Vec::new() };
            let indent = newline_with_indent(tree, parent);
            if followed {
                vec![upsert_whitespace_after(tree, node, indent)]
            } else {
                vec![upsert_whitespace_before(tree, node, indent)]
            }
        });
    }
}

impl AnnotationOnSeparateLine {
    fn has_annotation_before_constructor(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        self.code_style == CodeStyle::KtlintOfficial
            && tree.children(node).any(|c| tree.kind(c) == ANNOTATION_ENTRY)
            && tree.next_code_sibling(node).is_some_and(|s| tree.kind(s) == CONSTRUCTOR_KEYWORD)
    }

    fn should_wrap_annotations(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let grand_parent_kind = |c: NodeId| tree.parent(c).and_then(|p| tree.parent(p)).map(|g| tree.kind(g));
        let has_annotation_with_parameter = tree.children(node).any(|c| {
            is_annotation_entry_with_value_argument_list_that_should_be_wrapped(tree, c)
                && !matches!(grand_parent_kind(c), Some(VALUE_PARAMETER | VALUE_ARGUMENT))
                && tree.find_child(c, ANNOTATION_TARGET).is_none_or(|t| tree.node_text(t) != "receiver")
        });
        has_annotation_with_parameter
            || tree.children(node).any(|c| {
                tree.parent(c).is_some_and(|p| tree.kind(p) != ANNOTATION)
                    && !matches!(grand_parent_kind(c), Some(VALUE_PARAMETER | VALUE_ARGUMENT))
                    && is_preceded_by_other_annotation_entry_on_the_same_line(tree, c)
                    && is_last_annotation_entry(tree, c)
            })
            || self.has_annotation_before_constructor(tree, node)
    }

    fn visit_annotation_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if !self.should_wrap_annotations(tree, node) {
            return;
        }
        let expected_indent = if tree.kind(node) == ANNOTATED_EXPRESSION {
            self.indent_config.sibling_indent_of(tree, node)
        } else if self.has_annotation_before_constructor(tree, node) {
            match tree.parent(node) {
                Some(p) if tree.parent(p).is_some() => self.indent_config.sibling_indent_of(tree, p),
                _ => return,
            }
        } else {
            self.indent_config.parent_indent_of(tree, node)
        };
        let entries = tree.children(node).filter(|c| tree.kind(*c) == ANNOTATION_ENTRY).filter(|&e| {
            is_annotation_entry_with_value_argument_list_that_should_be_wrapped(tree, e)
                || !is_preceded_by_other_annotation_entry_without_parameters_on_the_same_line(tree, e)
        });
        for (index, entry) in entries.enumerate() {
            let Some(prev) = tree.kt_prev_leaf(entry) else { continue };
            if index == 0
                && self.code_style == CodeStyle::KtlintOfficial
                && annotation_on_same_line_as_closing_parenthesis_of_class_parameter_list(tree, prev)
            {
                continue;
            }
            if tree.is_white_space_with_newline(prev) {
                continue;
            }
            emit_with_fix(ctx, node, tree.start(prev), "Expected newline before annotation", || {
                let t = tree.node_text(prev);
                let keep = t.rfind('\n').map_or("", |i| &t[..i]);
                vec![upsert_whitespace_before(tree, prev, format!("{keep}{expected_indent}"))]
            });
        }
        let last_entry = tree.children(node).filter(|c| tree.kind(*c) == ANNOTATION_ENTRY).last();
        if let Some(prev) = last_entry.and_then(|e| tree.kt_next_code_leaf(tree.last_leaf(e))).and_then(|l| tree.kt_prev_leaf(l)) {
            if !tree.is_white_space_with_newline(prev) {
                emit_with_fix(ctx, node, tree.start(prev), "Expected newline after last annotation", || {
                    vec![upsert_whitespace_after(tree, prev, expected_indent.clone())]
                });
            }
        }
        if tree.kind(node) == ANNOTATED_EXPRESSION && !tree.next_code_sibling(node).is_some_and(|s| tree.kind(s) == OPERATION_REFERENCE) {
            if let Some(leaf) = tree.kt_next_code_leaf(tree.last_leaf(node)).and_then(|l| tree.kt_prev_leaf(l)) {
                if !tree.is_white_space_with_newline(leaf) {
                    emit_with_fix(ctx, node, tree.start(leaf), "Expected newline", || vec![upsert_whitespace_before(tree, leaf, tree.kt_indent(node))]);
                }
            }
        }
    }

    fn wrap_type_argument_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        let projections: Vec<NodeId> = tree.children(node).filter(|c| tree.kind(*c) == TYPE_PROJECTION).collect();
        for p in projections {
            let prev = tree.kt_prev_leaf(p).filter(|l| tree.is_white_space(*l));
            if prev.is_none_or(|l| tree.is_white_space_without_newline(l)) {
                emit_with_fix(ctx, node, tree.start(p) - 1, "Expected newline", || {
                    vec![upsert_whitespace_before(tree, p, self.indent_config.child_indent_of(tree, node))]
                });
            }
        }
        if let Some(gt) = tree.find_child(node, GT) {
            let prev = tree.kt_prev_leaf(gt).filter(|l| tree.is_white_space(*l));
            if prev.is_none_or(|l| tree.is_white_space_without_newline(l)) {
                emit_with_fix(ctx, node, tree.start(gt), "Expected newline", || {
                    vec![upsert_whitespace_before(tree, gt, self.indent_config.child_indent_of(tree, node))]
                });
            }
        }
    }
}


#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Tests overriding ANNOTATIONS_WITH_PARAMETERS_NOT_TO_BE_WRAPPED_PROPERTY are dropped: the detekt wrapper fixes it to "".
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/AnnotationRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "AnnotationOnSeparateLine";

/// Given a single annotation on same line before the annotated construct
#[test]
fn given_a_single_annotation_on_same_line_before_the_annotated_construct() {
    let code = r#"@FunctionalInterface class FooBar {
    @JvmField var foo: String
    @Test fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a single annotation on line above the annotated construct
#[test]
fn given_a_single_annotation_on_line_above_the_annotated_construct() {
    let code = r#"@FunctionalInterface
class FooBar {
    @JvmField
    var foo: String
    @Test
    fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an annotation with a parameter followed by a EOL comment
#[test]
fn given_an_annotation_with_a_parameter_followed_by_a_eol_comment() {
    let code = r#"@Suppress("Something") // some comment
class FooBar {
    @Suppress("Something") // some comment
    var foo: String
    @Suppress("Something") // some comment
    fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an annotation with a parameter on same line as annotation construct (possibly separated by a block comment or KDoc)
#[test]
fn given_an_annotation_with_a_parameter_on_same_line_as_annotation_construct_possibly_separat() {
    let code = r#"@Suppress("Something") class FooBar1 {
    @Suppress("Something") var foo: String
    @Suppress("Something") fun bar() {}
}
@Suppress("Something") /* some comment */ class FooBar2 {
    @Suppress("Something") /* some comment */ var foo: String
    @Suppress("Something") /* some comment */ fun bar() {}
}
@Suppress("Something") /** some comment */ class FooBar3 {
    @Suppress("Something") /** some comment */ var foo: String
    @Suppress("Something") /** some comment */ fun bar() {}
}"#;
    let formattedcode = r#"@Suppress("Something")
class FooBar1 {
    @Suppress("Something")
    var foo: String
    @Suppress("Something")
    fun bar() {}
}
@Suppress("Something") /* some comment */
class FooBar2 {
    @Suppress("Something") /* some comment */
    var foo: String
    @Suppress("Something") /* some comment */
    fun bar() {}
}
@Suppress("Something") /** some comment */
class FooBar3 {
    @Suppress("Something") /** some comment */
    var foo: String
    @Suppress("Something") /** some comment */
    fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 23, "Expected newline after last annotation"),
        (2, 27, "Expected newline after last annotation"),
        (3, 27, "Expected newline after last annotation"),
        (5, 42, "Expected newline after last annotation"),
        (6, 46, "Expected newline after last annotation"),
        (7, 46, "Expected newline after last annotation"),
        (9, 43, "Expected newline after last annotation"),
        (10, 47, "Expected newline after last annotation"),
        (11, 47, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given multiple annotations on same line as annotated construct
#[test]
fn given_multiple_annotations_on_same_line_as_annotated_construct() {
    let code = r#"@Foo @Bar class FooBar {
    @Foo @Bar var foo: String
    @Foo @Bar fun bar() {}
}"#;
    let formattedcode = r#"@Foo @Bar
class FooBar {
    @Foo @Bar
    var foo: String
    @Foo @Bar
    fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 10, "Expected newline after last annotation"),
        (2, 14, "Expected newline after last annotation"),
        (3, 14, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given an array of annotations on the same line as the annotated construct then do not report a violation
#[test]
fn given_an_array_of_annotations_on_the_same_line_as_the_annotated_construct_then_do_not_repo() {
    let code = r#"@[Foo Bar] class FooBar2 {
    @[Foo Bar] var foo: String
    @[Foo Bar] fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given multiple annotations on same line as annotated construct (without indentation)
#[test]
fn given_multiple_annotations_on_same_line_as_annotated_construct_without_indentation() {
    let code = r#"@JvmField @Volatile var foo: String"#;
    let formattedcode = r#"@JvmField @Volatile
var foo: String"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 20, "Expected newline after last annotation")]);
    t.assert_formatted(formattedcode);
}

/// Given multiple annotations on same line as annotated construct (without indentation but preceded by one or more blank line)
#[test]
fn given_multiple_annotations_on_same_line_as_annotated_construct_without_indentation_but_pre() {
    let code = r#"@JvmField @Volatile var foo: String"#;
    let formattedcode = r#"@JvmField @Volatile
var foo: String"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 20, "Expected newline after last annotation")]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation with a parameter not followed by a space but on same line as annotated construct
#[test]
fn given_an_annotation_with_a_parameter_not_followed_by_a_space_but_on_same_line_as_annotated() {
    let code = r#"@Suppress("Something")class FooBar {
    @Suppress("Something")var foo: String
    @Suppress("Something")fun bar() {}
}"#;
    let formattedcode = r#"@Suppress("Something")
class FooBar {
    @Suppress("Something")
    var foo: String
    @Suppress("Something")
    fun bar() {}
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 22, "Expected newline after last annotation"),
        (2, 26, "Expected newline after last annotation"),
        (3, 26, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a multiline annotation and annotated construct on same line as closing parenthesis of the annotation
#[test]
fn given_a_multiline_annotation_and_annotated_construct_on_same_line_as_closing_parenthesis_o() {
    let code = r#"class FooBar {
    @Foo(
        groups = [
            "a",
            "b"
        ]
    ) val bar: Any
}"#;
    let formattedcode = r#"class FooBar {
    @Foo(
        groups = [
            "a",
            "b"
        ]
    )
    val bar: Any
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(7, 6, "Expected newline after last annotation")]);
    t.assert_formatted(formattedcode);
}

/// Issue 497 - Given a data class
#[test]
fn issue_497_given_a_data_class() {
    let code = r#"data class Foo(val bar: String)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 509 - Given a overridden function class
#[test]
fn issue_509_given_a_overridden_function_class() {
    let code = r#"override fun foo()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 552 - Given multiple blank lines before annotation
#[test]
fn issue_552_given_multiple_blank_lines_before_annotation() {
    let code = r#"

@JvmField
var foo: String"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 642 - Given annotations on method parameters on same line as parameter
#[test]
fn issue_642_given_annotations_on_method_parameters_on_same_line_as_parameter() {
    let code = r#"fun foo1(
    @Path("fooId") fooId: String,
    @Path("bar") bar: String,
    @Body body: Foo
): Completable

fun foo2(@Query("include") include: String? = null, @QueryMap fields: Map<String, String> = emptyMap()): Single

fun foo3(@Path("fooId") fooId: String): Completable"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 642 - Given annotations on constructor parameters on same line as parameter
#[test]
fn issue_642_given_annotations_on_constructor_parameters_on_same_line_as_parameter() {
    let code = r#"class Foo(@Path("fooId") val fooId: String)
class Bar(
    @NotNull("fooId") val fooId: String,
    @NotNull("bar") bar: String
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 642 - Given annotations on arguments on same line as argument
#[test]
fn issue_642_given_annotations_on_arguments_on_same_line_as_argument() {
    let code = r#"val foo =
    foo(
        @ExpressionStringAnn("foo") "test",
        @ExpressionIntAnn("bar") 42
    )"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature having annotated parameters, then allow the annotation to be on the same line as the annotated construct
#[test]
fn given_a_function_signature_having_annotated_parameters_then_allow_the_annotation_to_be_on() {
    let code = r#"fun foo(
    a: Int,
    @Bar1 b: Int,
    @Bar1 @Bar2 c: Int,
    @Bar3("bar3") @Bar1 d: Int
) {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 740 - Given multiple annotations and ending with a EOL comment before annotated construct
#[test]
fn issue_740_given_multiple_annotations_and_ending_with_a_eol_comment_before_annotated_constr() {
    let code = r#"annotation class A
annotation class B

@A // comment
@B
fun foo1() {}

@A
@B // comment
fun foo2() {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an annotation at file level > Issue 714 - Given a file annotation without parameter on same line as package
#[test]
fn given_an_annotation_at_file_level_issue_714_given_a_file_annotation_without_parameter_on_s() {
    let code = r#"@file:JvmName package foo.bar"#;
    let formattedcode = r#"@file:JvmName

package foo.bar"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 15, "File annotations should be separated from file contents with a blank line")]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation at file level > Given a file annotation with parameter followed by a blank line
#[test]
fn given_an_annotation_at_file_level_given_a_file_annotation_with_parameter_followed_by_a_bla() {
    let code = r#"@file:JvmName("FooClass")

package foo.bar"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an annotation at file level > Issue 624 - Given a file annotation with parameter on same line as package
#[test]
#[ignore = "autocorrect output differs"]
fn given_an_annotation_at_file_level_issue_624_given_a_file_annotation_with_parameter_on_same() {
    let code = r#"@file:JvmName("FooClass") package foo.bar"#;
    let formattedcode = r#"@file:JvmName("FooClass")

package foo.bar"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 26, "Expected newline after last annotation"),
        (1, 27, "File annotations should be separated from file contents with a blank line"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation at file level > Issue 714 - Given a file annotation on the line above the package statement but without blank line in between
#[test]
fn given_an_annotation_at_file_level_issue_714_given_a_file_annotation_on_the_line_above_the() {
    let code = r#"@file:JvmName
package foo.bar"#;
    let formattedcode = r#"@file:JvmName

package foo.bar"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "File annotations should be separated from file contents with a blank line")]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation at file level > Issue 714 - Given a file annotation followed by an EOL comment, on the line above the package statement but without blank line in between
#[test]
fn given_an_annotation_at_file_level_issue_714_given_a_file_annotation_followed_by_an_eol_com() {
    let code = r#"@file:JvmName  // comment
package foo.bar"#;
    let formattedcode = r#"@file:JvmName  // comment

package foo.bar"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "File annotations should be separated from file contents with a blank line")]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation at file level > Issue 714 - Given a file annotation followed by an block comment, on the same line as the package statement
#[test]
fn given_an_annotation_at_file_level_issue_714_given_a_file_annotation_followed_by_an_block_c() {
    let code = r#"@file:JvmName /* comment */ package foo.bar"#;
    let formattedcode = r#"@file:JvmName /* comment */

package foo.bar"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 29, "File annotations should be separated from file contents with a blank line")]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation at file level > lint file annotations should be separated with a blank line in script 1
#[test]
fn given_an_annotation_at_file_level_lint_file_annotations_should_be_separated_with_a_blank_l() {
    let code = r#"@file:Suppress("UnstableApiUsage")
pluginManagement {
}"#;
    let formattedcode = r#"@file:Suppress("UnstableApiUsage")

pluginManagement {
}"#;
    let t = lint(ID, code).script();
    t.assert_violations(&[(2, 1, "File annotations should be separated from file contents with a blank line")]);
    t.assert_formatted(formattedcode);
}

/// Given a receiver with annotation having a parameter should not be separate line
#[test]
fn given_a_receiver_with_annotation_having_a_parameter_should_not_be_separate_line() {
    let code = r#"annotation class Ann(val arg: Int = 0)

fun @receiver:Ann(1) String.test() {}
"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1539 - Given an annotation with parameter followed by an EOL comment and followed by another annotation
#[test]
fn issue_1539_given_an_annotation_with_parameter_followed_by_an_eol_comment_and_followed_by_a() {
    let code = r#"@Suppress("Something") // some comment
@Bar
class Foo"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1539 - Given an annotation with parameter followed by an EOL comment on separate line before annotated construct
#[test]
fn issue_1539_given_an_annotation_with_parameter_followed_by_an_eol_comment_on_separate_line() {
    let code = r#"@Suppress("Something")
// some comment between last annotation and annotated construct
class Foo"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given multiple annotations on the same line without parameter but above the annotated construct
#[test]
fn given_multiple_annotations_on_the_same_line_without_parameter_but_above_the_annotated_cons() {
    let code = r#"@Foo1 @Foo2
fun foo() {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a line containing multiple annotations without parameters and another line with another annotation
#[test]
fn given_a_line_containing_multiple_annotations_without_parameters_and_another_line_with_anot() {
    let code = r#"@Foo1
@Foo2 @Foo3
fun foo() {}"#;
    let formattedcode = r#"@Foo1
@Foo2
@Foo3
fun foo() {}"#;
    let t = lint(ID, code).script();
    t.assert_violations(&[(2, 7, "All annotations should either be on a single line or all annotations should be on a separate line")]);
    t.assert_formatted(formattedcode);
}

/// Given an annotated expression on same line as annotated construct and no annotation contains a parameter
#[test]
fn given_an_annotated_expression_on_same_line_as_annotated_construct_and_no_annotation_contai() {
    let code = r#"fun foo() = @Bar1 @Bar2 bar()"#;
    let formattedcode = r#"fun foo() =
    @Bar1 @Bar2
    bar()"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 12, "Expected newline before annotation"),
        (1, 24, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation with multiple annotation entries then do not force wrapping of the entries
#[test]
fn given_an_annotation_with_multiple_annotation_entries_then_do_not_force_wrapping_of_the_ent() {
    let code = r#"@[JvmStatic Provides]
fun foo() = 42"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Array syntax annotations, Issue #1765 > annotation preceded by array syntax annotation
#[test]
fn array_syntax_annotations_issue_1765_annotation_preceded_by_array_syntax_annotation() {
    let code = r#"class Main {
    @[Foo1 Foo2] @Foo3
    fun foo() {}
}"#;
    let formattedcode = r#"class Main {
    @[Foo1 Foo2]
    @Foo3
    fun foo() {}
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 5, "@[...] style annotations should be on a separate line from other annotations.")]);
    t.assert_formatted(formattedcode);
}

/// Array syntax annotations, Issue #1765 > annotation followed by array syntax annotation
#[test]
fn array_syntax_annotations_issue_1765_annotation_followed_by_array_syntax_annotation() {
    let code = r#"@Foo3 @[Foo1 Foo2]
fun foo() {}"#;
    let formattedcode = r#"@Foo3
@[Foo1 Foo2]
fun foo() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 7, "@[...] style annotations should be on a separate line from other annotations.")]);
    t.assert_formatted(formattedcode);
}

/// Given a single annotation on same line as a type parameter then do not report a violation
#[test]
fn given_a_single_annotation_on_same_line_as_a_type_parameter_then_do_not_report_a_violation() {
    let code = r#"@Target(AnnotationTarget.TYPE)
annotation class Foo
val foo1: List<@Foo String> = emptyList()
val foo2 = emptyList<@Foo String>()
val foo3: Map<@Foo String, @Foo String> = emptyMap()
val foo4 = emptyMap<@Foo String, @Foo String>()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given an annotation with parameter on followed by another modifier on the next line then do not report a violation
#[test]
fn given_an_annotation_with_parameter_on_followed_by_another_modifier_on_the_next_line_then_d() {
    let code = r#"@Target(AnnotationTarget.TYPE)
annotation class Foo"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1725 - Given multiple annotations on same line as a type parameter > Given a list with multiple annotations on its type
#[test]
#[ignore = "autocorrect output differs"]
fn issue_1725_given_multiple_annotations_on_same_line_as_a_type_parameter_given_a_list_with_m() {
    let code = r#"val fooBar: List<@Foo @Bar String> = emptyList()"#;
    let formattedcode = r#"val fooBar: List<
    @Foo @Bar
    String
    > = emptyList()"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 17, "Expected newline"),
        (1, 17, "Expected newline before annotation"),
        (1, 27, "Expected newline after last annotation"),
        (1, 34, "Expected newline"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given an array of annotations on same line as a type parameter > Given a list with an array of annotations on its type
#[test]
fn given_an_array_of_annotations_on_same_line_as_a_type_parameter_given_a_list_with_an_array() {
    let code = r#"val fooBar: List<@[Foo Bar] String> = emptyList()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class with a primary constructor > Issue 628 - Given a non-ktlint_official code style and an annotation followed by other modifier before the primary constructor (non ktlint_official code style)
#[test]
fn given_a_class_with_a_primary_constructor_issue_628_given_a_non_ktlint_official_code_style() {
    let code = r#"class Foo @Inject internal constructor()"#;
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a class with a primary constructor > Given ktlint_official code style > Issue 628 - Given an annotation followed by other modifier before the primary constructor (ktlint_official code style)
#[test]
fn given_ktlint_official_code_style_issue_628_given_an_annotation_followed_by_other_modifier() {
    let code = r#"class Foo @Inject internal constructor()"#;
    let formattedcode = r#"class Foo
    @Inject
    internal constructor()"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (1, 10, "Expected newline before annotation"),
        (1, 18, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a class with a primary constructor > Given ktlint_official code style > Given annotations without parameters
#[test]
fn given_ktlint_official_code_style_given_annotations_without_parameters() {
    let code = r#"data class Foo @Bar1 @Bar2 constructor(private val foobar: Int) {
    fun foo(): String = "foo"
}"#;
    let formattedcode = r#"data class Foo
    @Bar1 @Bar2
    constructor(private val foobar: Int) {
    fun foo(): String = "foo"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (1, 15, "Expected newline before annotation"),
        (1, 27, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a class with a primary constructor > Given ktlint_official code style > Given single annotation without parameter
#[test]
fn given_ktlint_official_code_style_given_single_annotation_without_parameter() {
    let code = r#"data class Foo @Bar1 constructor(private val foobar: Int) {
    fun foo(): String = "foo"
}"#;
    let formattedcode = r#"data class Foo
    @Bar1
    constructor(private val foobar: Int) {
    fun foo(): String = "foo"
}"#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (1, 15, "Expected newline before annotation"),
        (1, 21, "Expected newline after last annotation"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given an annotation with parameter preceded by a blank line then do not remove the blank line
#[test]
fn given_an_annotation_with_parameter_preceded_by_a_blank_line_then_do_not_remove_the_blank_l() {
    let code = r#"val foo = "foo"

@Bar("bar")
fun bar() = "bar""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a try-finally containing an annotated expression
#[test]
fn given_a_try_finally_containing_an_annotated_expression() {
    let code = r#"val foo = try {
    @Bar("bar")
    bar()
} finally {
    // something
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class with a super type list starting with an annotation having parameter
#[test]
fn given_a_class_with_a_super_type_list_starting_with_an_annotation_having_parameter() {
    let code = r#"class Foo(
    bar: Bar,
) : @Suppress("DEPRECATION")
    FooBar()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2399 - Given a type projection with an annotated type reference
#[test]
fn issue_2399_given_a_type_projection_with_an_annotated_type_reference() {
    let code = r#"val foo: List<
    @Bar("bar")
    Any,
>? = null"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2955 - Given an annotated expression followed by an operation reference
#[test]
fn issue_2955_given_an_annotated_expression_followed_by_an_operation_reference() {
    let code = r#"fun foo() =
    @Suppress("DEPRECATION")
    false != true"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
