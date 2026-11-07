//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ParameterListSpacingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Settings from detekt-rules-ktlint-wrapper ParameterListSpacing.kt (detekt contributors;
//! Apache License 2.0): `maxLineLength`.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, max_line_length, remove, replace, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterListSpacing",
            rule_set: RULE_SET,
            description: "Ensure consistent spacing inside the parameter list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ParameterListSpacing { meta: meta.clone(), max_line_length: max_line_length(config) })
        },
    }
}

struct ParameterListSpacing {
    meta: RuleMeta,
    max_line_length: usize,
}

/// All findings are emitted while visiting the VALUE_PARAMETER_LIST (`list`).
fn remove_unexpected_white_space(ctx: &mut FileContext<'_>, list: NodeId, ws: NodeId) {
    let tree = ctx.tree;
    emit_with_fix(ctx, list, tree.start(ws), "Unexpected whitespace", || vec![remove(tree, ws)]);
}

fn replace_with_single_space(ctx: &mut FileContext<'_>, list: NodeId, ws: NodeId) {
    let tree = ctx.tree;
    emit_with_fix(ctx, list, tree.start(ws), "Expected a single space", || vec![replace(tree, ws, " ")]);
}

/// `addMissingWhiteSpaceAfterMe(node)` for a COLON or COMMA.
fn add_missing_white_space_after(ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
    let tree = ctx.tree;
    let message = format!("Whitespace after '{}' is missing", tree.node_text(node));
    emit_with_fix(ctx, list, tree.start(node), message, || vec![upsert_whitespace_after(tree, node, " ")]);
}

fn is_not_single_space(ctx: &FileContext<'_>, ws: NodeId) -> bool {
    ctx.tree.node_text(ws) != " "
}

impl ParameterListSpacing {
    fn visit_value_parameter_list(&self, ctx: &mut FileContext<'_>, list: NodeId) {
        let tree = ctx.tree;
        let count_value_parameters = tree.children(list).filter(|c| tree.kind(*c) == VALUE_PARAMETER).count();
        // `containsNoComments()` (comments are single tokens here, KDoc included)
        let contains_no_comments = !tree.children(list).any(|c| tree.is_part_of_comment(c));
        let mut value_parameter_count = 0;
        for el in tree.children(list) {
            match tree.kind(el) {
                WHITE_SPACE => {
                    let is_indent = tree.is_white_space_with_newline(el);
                    if count_value_parameters == 0 && contains_no_comments {
                        remove_unexpected_white_space(ctx, list, el);
                    } else if value_parameter_count == 0 && !is_indent {
                        // whitespace before first parameter; with comments it is left to the comment
                        // spacing rule which requires a whitespace before an EOL comment
                        if contains_no_comments {
                            remove_unexpected_white_space(ctx, list, el);
                        }
                    } else if value_parameter_count == count_value_parameters && !is_indent {
                        // whitespace after the last parameter (see above for comments)
                        if contains_no_comments {
                            remove_unexpected_white_space(ctx, list, el);
                        }
                    } else if tree.next_code_sibling(el).is_some_and(|s| tree.kind(s) == COMMA) {
                        // No whitespace between parameter name and comma allowed
                        remove_unexpected_white_space(ctx, list, el);
                    } else if !is_indent && is_not_single_space(ctx, el) {
                        // ktlint requires (and would crash otherwise) that the whitespace follows a
                        // comma; malformed lists are skipped instead.
                        if tree.prev_code_sibling(el).is_some_and(|s| tree.kind(s) == COMMA) {
                            replace_with_single_space(ctx, list, el);
                        }
                    }
                }
                COMMA => {
                    // Comma, except when it is the trailing comma, must be followed by whitespace
                    if tree.kt_next_leaf(el).is_some_and(|n| !tree.is_white_space(n) && tree.kind(n) != RPAR) {
                        add_missing_white_space_after(ctx, list, el);
                    }
                }
                VALUE_PARAMETER => {
                    value_parameter_count += 1;
                    self.visit_value_parameter(ctx, list, el);
                }
                _ => {}
            }
        }
    }

    fn visit_value_parameter(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        self.visit_modifier_list(ctx, list, node);
        self.remove_white_space_between_parameter_identifier_and_colon(ctx, list, node);
        self.fix_white_space_after_colon_in_parameter(ctx, list, node);
    }

    fn visit_modifier_list(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let Some(modifier_list) = tree.find_child(node, MODIFIER_LIST) else { return };
        // removeWhiteSpaceBetweenModifiersInList
        for ws in tree.children(modifier_list) {
            if tree.is_white_space(ws) {
                self.visit_white_space_after_modifier(ctx, list, ws);
            }
        }
        // removeWhiteSpaceBetweenModifierListAndParameterIdentifier
        if let Some(ws) = tree.next_sibling(modifier_list).filter(|n| tree.is_white_space(*n)) {
            self.visit_white_space_after_modifier(ctx, list, ws);
        }
    }

    fn visit_white_space_after_modifier(&self, ctx: &mut FileContext<'_>, list: NodeId, ws: NodeId) {
        let tree = ctx.tree;
        // Ignore when the modifier is an annotation which is placed on a separate line
        if tree.is_white_space_with_newline(ws) && self.preceding_modifier(ctx, ws).is_some_and(|m| tree.kind(m) == ANNOTATION_ENTRY) {
            return;
        }
        if is_not_single_space(ctx, ws) {
            replace_with_single_space(ctx, list, ws);
        }
    }

    /// `getPrecedingModifier()`.
    fn preceding_modifier(&self, ctx: &FileContext<'_>, ws: NodeId) -> Option<NodeId> {
        let tree = ctx.tree;
        let prev_code_sibling = tree.prev_code_sibling(ws)?;
        if tree.kind(prev_code_sibling) == MODIFIER_LIST {
            tree.last_child(prev_code_sibling)
        } else {
            Some(prev_code_sibling)
        }
    }

    fn remove_white_space_between_parameter_identifier_and_colon(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        if let Some(ws) = tree.find_child(node, COLON).and_then(|c| tree.kt_prev_leaf(c)).filter(|p| tree.is_white_space(*p)) {
            remove_unexpected_white_space(ctx, list, ws);
        }
    }

    fn fix_white_space_after_colon_in_parameter(&self, ctx: &mut FileContext<'_>, list: NodeId, node: NodeId) {
        let tree = ctx.tree;
        let Some(colon) = tree.find_child(node, COLON) else { return };
        let Some(ws) = tree.kt_next_leaf(colon).filter(|n| tree.is_white_space(*n)) else {
            add_missing_white_space_after(ctx, list, colon);
            return;
        };
        // `isTypeReferenceWithModifierList()`
        let type_reference_with_modifier_list =
            tree.find_child(node, TYPE_REFERENCE).is_some_and(|t| tree.find_child(t, MODIFIER_LIST).is_some());
        if type_reference_with_modifier_list && tree.is_white_space_with_newline(ws) {
            // Allow the type to be wrapped to the next line when it has a modifier:
            //   data class Foo(
            //       val bar:
            //           @FooBar("foobar")
            //           Bar,
            //   )
        } else if self.has_type_reference_which_does_not_fit_on_same_line_as_colon(ctx, ws) {
            // Allow the type to be wrapped to the next line when the type does not fit on same line
            // as colon:
            //   class Foo(
            //       val someReallyLongFieldNameUsedInMyClass:
            //           SomeReallyLongDependencyClass
            //   )
        } else if is_not_single_space(ctx, ws) {
            replace_with_single_space(ctx, list, ws);
        }
    }

    /// `hasTypeReferenceWhichDoesNotFitOnSameLineAsColon()` for the whitespace after the colon.
    fn has_type_reference_which_does_not_fit_on_same_line_as_colon(&self, ctx: &FileContext<'_>, ws: NodeId) -> bool {
        let tree = ctx.tree;
        if !tree.is_white_space_with_newline(ws) {
            return false;
        }
        let Some(type_reference) = tree.next_code_sibling(ws).filter(|s| tree.kind(*s) == TYPE_REFERENCE) else {
            return false;
        };
        let line_length = |node: NodeId| {
            let leaves = tree.leaves_on_line(node);
            tree.line_length(tree.drop_trailing_eol_comment(&leaves))
        };
        let text = tree.node_text(ws);
        let indent = text.rfind('\n').map_or(text, |i| &text[i + 1..]);
        // length of the previous line + single space before the type reference - indent before the
        // type reference + length of the line containing the type reference
        let length = line_length(ws) + 1 + line_length(type_reference) - utf16_len(indent);
        length > self.max_line_length
    }
}

impl Rule for ParameterListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &list in ctx.nodes(VALUE_PARAMETER_LIST) {
            self.visit_value_parameter_list(ctx, list);
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ParameterListSpacingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ParameterListSpacing";

/// Given a function signature which does not contain redundant spaces then do no reformat
#[test]
fn given_a_function_signature_which_does_not_contain_redundant_spaces_then_do_no_reformat() {
    let code = r#"fun foo(a: Any, vararg b: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature without parameters but with at least one space between the parenthesis then reformat
#[test]
fn given_a_function_signature_without_parameters_but_with_at_least_one_space_between_the_pare() {
    let code = r#"fun foo( ) = "some-result""#;
    let formattedcode = r#"fun foo() = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature without parameters but with at least one newline between the parenthesis then reformat
#[test]
fn given_a_function_signature_without_parameters_but_with_at_least_one_newline_between_the_pa() {
    let code = r#"fun foo(
) = "some-result""#;
    let formattedcode = r#"fun foo() = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature without parameters but containing an EOL comment in the parameter list then do not reformat
#[test]
fn given_a_function_signature_without_parameters_but_containing_an_eol_comment_in_the_paramet() {
    let code = r#"data class Foo @JvmOverloads constructor( // some comment
)
@JvmOverloads fun foo1( // some comment
)
fun foo2(
    // some comment
)
fun foo3(
    /* some comment */
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature without parameters but containing an EOL comment not preceded by a whitespace then avoid conflict with comment spacing rule
#[test]
fn given_a_function_signature_without_parameters_but_containing_an_eol_comment_not_preceded_b() {
    let code = r#"data class Foo @JvmOverloads constructor(// some comment
)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationForAdditionalRule(...)
    let t = lint(ID, code);
}

/// Given a function signature with at least one space before the first parameter then reformat
#[test]
fn given_a_function_signature_with_at_least_one_space_before_the_first_parameter_then_reforma() {
    let code = r#"fun foo( a: Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 9, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with a newline before the first parameter then do not reformat
#[test]
fn given_a_function_signature_with_a_newline_before_the_first_parameter_then_do_not_reformat() {
    let code = r#"fun foo(
    a: Any
) = "some-result""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature with at least one space after the last parameter then reformat
#[test]
fn given_a_function_signature_with_at_least_one_space_after_the_last_parameter_then_reformat() {
    let code = r#"fun foo(a: Any ) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 15, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with a newline after the last parameter then do not reformat
#[test]
fn given_a_function_signature_with_a_newline_after_the_last_parameter_then_do_not_reformat() {
    let code = r#"fun foo(
    a: Any
) = "some-result""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature with at least one space between the parameter name and the colon then reformat
#[test]
fn given_a_function_signature_with_at_least_one_space_between_the_parameter_name_and_the_colo() {
    let code = r#"fun foo(a : Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 10, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with at least one newline between the parameter name and the colon then reformat
#[test]
fn given_a_function_signature_with_at_least_one_newline_between_the_parameter_name_and_the_co() {
    let code = r#"fun foo(a
    : Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 10, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature without space between the colon and the parameter type then reformat
#[test]
fn given_a_function_signature_without_space_between_the_colon_and_the_parameter_type_then_ref() {
    let code = r#"fun foo(a:Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 10, "Whitespace after ':' is missing")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with too many spaces between the colon and the parameter type then reformat
#[test]
fn given_a_function_signature_with_too_many_spaces_between_the_colon_and_the_parameter_type_t() {
    let code = r#"fun foo(a:  Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 11, "Expected a single space")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with a new line between the colon and the parameter type then reformat
#[test]
fn given_a_function_signature_with_a_new_line_between_the_colon_and_the_parameter_type_then_r() {
    let code = r#"fun foo(a:
Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 11, "Expected a single space")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with too many spaces between the modifier list and parameter name then reformat
#[test]
fn given_a_function_signature_with_too_many_spaces_between_the_modifier_list_and_parameter_na() {
    let code = r#"fun foo1(vararg  a: Any) = "some-result"
inline fun foo2(noinline  bar: () -> Unit) {
    bar()
}
inline fun foo3(crossinline  bar: () -> Unit) {
    bar()
}"#;
    let formattedcode = r#"fun foo1(vararg a: Any) = "some-result"
inline fun foo2(noinline bar: () -> Unit) {
    bar()
}
inline fun foo3(crossinline bar: () -> Unit) {
    bar()
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 16, "Expected a single space"),
        (2, 25, "Expected a single space"),
        (5, 28, "Expected a single space"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with at least one newline between the modifier list and parameter name then reformat
#[test]
fn given_a_function_signature_with_at_least_one_newline_between_the_modifier_list_and_paramet() {
    let code = r#"fun foo1(vararg
a: Any) = "some-result"
inline fun foo2(noinline
bar: () -> Unit) {
    bar()
}
inline fun foo3(crossinline
bar: () -> Unit) {
    bar()
}"#;
    let formattedcode = r#"fun foo1(vararg a: Any) = "some-result"
inline fun foo2(noinline bar: () -> Unit) {
    bar()
}
inline fun foo3(crossinline bar: () -> Unit) {
    bar()
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 16, "Expected a single space"),
        (3, 25, "Expected a single space"),
        (7, 28, "Expected a single space"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with too many spaces between the modifiers in the modifier list then reformat
#[test]
fn given_a_function_signature_with_too_many_spaces_between_the_modifiers_in_the_modifier_list() {
    let code = r#"// The code example below not make sense. Its importance is that modifier list can contain multiple elements
fun foo(vararg  noinline  crossinline  a: Any) = "some-result""#;
    let formattedcode = r#"// The code example below not make sense. Its importance is that modifier list can contain multiple elements
fun foo(vararg noinline crossinline a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 15, "Expected a single space"),
        (2, 25, "Expected a single space"),
        (2, 38, "Expected a single space"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with newlines between the modifiers in the modifier list then reformat
#[test]
fn given_a_function_signature_with_newlines_between_the_modifiers_in_the_modifier_list_then_r() {
    let code = r#"// The code example below not make sense. Its importance is that modifier list can contain multiple elements
fun foo(
    vararg
    noinline
    crossinline
    a: Any
) = "some-result""#;
    let formattedcode = r#"// The code example below not make sense. Its importance is that modifier list can contain multiple elements
fun foo(
    vararg noinline crossinline a: Any
) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (3, 11, "Expected a single space"),
        (4, 13, "Expected a single space"),
        (5, 16, "Expected a single space"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with an annotated parameter and annotations separated by newlines then do not reformat
#[test]
fn given_a_function_signature_with_an_annotated_parameter_and_annotations_separated_by_newlin() {
    let code = r#"fun foo(
    @Bar1(value = "bar1")
    @Bar2(value = "bar2")
    a: Any
) = "some-result""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature with multiple parameters and at least one space before the comma separating the parameters then reformat
#[test]
fn given_a_function_signature_with_multiple_parameters_and_at_least_one_space_before_the_comm() {
    let code = r#"fun foo(a: Any  , b: Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any, b: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 15, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with multiple parameters and at least one newline before the comma separating the parameters then reformat
#[test]
fn given_a_function_signature_with_multiple_parameters_and_at_least_one_newline_before_the_co() {
    let code = r#"fun foo(a: Any
, b: Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any, b: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 15, "Unexpected whitespace")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with multiple parameters and no whitespace after the comma separating the parameters then reformat
#[test]
fn given_a_function_signature_with_multiple_parameters_and_no_whitespace_after_the_comma_sepa() {
    let code = r#"fun foo(a: Any,b: Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any, b: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 15, "Whitespace after ',' is missing")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with multiple parameters and too many spaces after the comma separating the parameters then reformat
#[test]
fn given_a_function_signature_with_multiple_parameters_and_too_many_spaces_after_the_comma_se() {
    let code = r#"fun foo(a: Any,  b: Any) = "some-result""#;
    let formattedcode = r#"fun foo(a: Any, b: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 16, "Expected a single space")]);
    t.assert_formatted(formattedcode);
}

/// Given a function signature with multiple parameters and a newline after the comma separating the parameters then do not reformat
#[test]
fn given_a_function_signature_with_multiple_parameters_and_a_newline_after_the_comma_separati() {
    let code = r#"fun foo(
    a: Any,
    b: Any
) = "some-result""#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function signature with multiple spacing errors in the parameters then reformat all
#[test]
fn given_a_function_signature_with_multiple_spacing_errors_in_the_parameters_then_reformat_al() {
    let code = r#"fun foo(c :Any, d :   Any,   b :  Any ,  vararg  a :  Any ) = "some-result""#;
    let formattedcode = r#"fun foo(c: Any, d: Any, b: Any, vararg a: Any) = "some-result""#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 10, "Unexpected whitespace"),
        (1, 11, "Whitespace after ':' is missing"),
        (1, 18, "Unexpected whitespace"),
        (1, 20, "Expected a single space"),
        (1, 27, "Expected a single space"),
        (1, 31, "Unexpected whitespace"),
        (1, 33, "Expected a single space"),
        (1, 38, "Unexpected whitespace"),
        (1, 40, "Expected a single space"),
        (1, 48, "Expected a single space"),
        (1, 51, "Unexpected whitespace"),
        (1, 53, "Expected a single space"),
        (1, 58, "Unexpected whitespace"),
    ]);
    t.assert_formatted(formattedcode);
}

/// 1509 - Given that a parameter in the list is followed by a comment then do not remove the space before the EOL-comment
#[test]
fn t_1509_given_that_a_parameter_in_the_list_is_followed_by_a_comment_then_do_not_remove_the() {
    let code = r#"data class Foo(
  private val bar1: Boolean, // Some comment
  private val bar2: Boolean, /* Some comment */
  private val bar2: Boolean,
       /* Some comment */
  private val bar3: Boolean, // Some comment
  private val bar4: Boolean, /* Some comment */
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a function literal with a trailing comma in the parameter list and arrow on the next line then do not report a violation
#[test]
fn given_a_function_literal_with_a_trailing_comma_in_the_parameter_list_and_arrow_on_the_next() {
    let code = r#"val foo = {
        string: String,
        int: Int,
    ->
    // do something
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class with a parameter having an annotated type on a separate line then do not report a violation
#[test]
fn given_a_class_with_a_parameter_having_an_annotated_type_on_a_separate_line_then_do_not_rep() {
    let code = r#"data class Foo(
    val bar:
        @FooBar("foobar")
        Bar,
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2488 - Given a parameter with type reference which does not fit on a single line
#[test]
fn issue_2488_given_a_parameter_with_type_reference_which_does_not_fit_on_a_single_line() {
    let code = r#"// Max line length marker:          #
class Foo(
    val foooooooooooo:
        Foooooooooooo,
    val fooooooooooooX:
        Foooooooooooo,
)"#;
    let formattedcode = r#"// Max line length marker:          #
class Foo(
    val foooooooooooo: Foooooooooooo,
    val fooooooooooooX:
        Foooooooooooo,
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[(3, 23, "Expected a single space")]);
    t.assert_formatted(formattedcode);
}

/// Issue 2794 - Given a single line function signature and the last parameter is followed by a trailing comma
#[test]
fn issue_2794_given_a_single_line_function_signature_and_the_last_parameter_is_followed_by_a() {
    let code = r#"fun foo(bar: Int,) {
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
