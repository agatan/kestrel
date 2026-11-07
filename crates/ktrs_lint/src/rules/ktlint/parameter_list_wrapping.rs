//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ParameterListWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` / `maxLineLength` properties from detekt-rules-ktlint-wrapper
//! ParameterListWrapping.kt (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::nav_ktlint::utf16_len;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{
    code_style, emit, emit_with_fix, insert_at, max_line_length, remove, replace, upsert_whitespace_after,
    upsert_whitespace_before, CodeStyle, IndentConfig, RULE_SET,
};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterListWrapping",
            rule_set: RULE_SET,
            description: "Detects mis-aligned parameter lists",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(ParameterListWrapping {
                meta: meta.clone(),
                code_style: code_style(config),
                indent_config: IndentConfig::from_config(config),
                max_line_length: max_line_length(config),
            })
        },
    }
}

struct ParameterListWrapping {
    meta: RuleMeta,
    code_style: CodeStyle,
    indent_config: IndentConfig,
    max_line_length: usize,
}

impl Rule for ParameterListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(NULLABLE_TYPE) {
            self.visit_nullable_type(ctx, node);
        }
        for &node in ctx.nodes(VALUE_PARAMETER_LIST) {
            self.visit_parameter_list(ctx, node);
        }
    }
}

impl ParameterListWrapping {
    fn visit_nullable_type(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // skip when max line length is not exceeded
        if tree.kt_column(node) - 1 + utf16_len(tree.node_text(node)) <= self.max_line_length {
            return;
        }
        if !is_function_type_with_non_empty_value_parameter_list(tree, node) {
            return;
        }
        if let Some(lpar) = tree.find_child(node, LPAR) {
            if !tree.kt_next_leaf(lpar).is_some_and(|l| tree.is_white_space_with_newline(l)) {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(lpar) + 1,
                    "Expected new line before function type as it does not fit on a single line",
                    || vec![upsert_whitespace_after(tree, lpar, self.indent_config.child_indent_of(tree, node))],
                );
            }
        }
        if let Some(rpar) = tree.find_child(node, RPAR) {
            if !tree.kt_prev_leaf(rpar).is_some_and(|l| tree.is_white_space_with_newline(l)) {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(rpar),
                    "Expected new line after function type as it does not fit on a single line",
                    || vec![upsert_whitespace_before(tree, rpar, self.indent_config.parent_indent_of(tree, node))],
                );
            }
        }
    }

    fn need_to_wrap_parameter_list(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let ktlint_official = self.code_style == CodeStyle::KtlintOfficial;
        if has_no_parameters(tree, node) {
            false
        } else if !ktlint_official && is_part_of_function_literal(tree, node) {
            false
        } else if ktlint_official && contains_annotated_parameter(tree, node) {
            true
        } else if ktlint_official
            && is_part_of_function_literal_starting_on_same_line_as_closing_parenthesis_of_preceding_reference_expression(
                tree, node,
            )
        {
            false
        } else {
            tree.text_contains(node, '\n') || self.is_on_line_exceeding_max_line_length(tree, node)
        }
    }

    fn visit_parameter_list(&self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        if is_preceded_by_comment(tree, node) {
            emit(ctx, node, tree.start(node), "Parameter list should not be preceded by a comment");
        } else if self.need_to_wrap_parameter_list(tree, node) {
            for child in tree.children(node) {
                self.wrap_parameter_in_list(ctx, node, child);
            }
        }
    }

    fn intended_indent(&self, tree: &SyntaxTree, list: NodeId, child: NodeId) -> String {
        // `isFunWithTypeParameterListInFront()` checks `elementType == FUN` on the parameter list
        // itself and hence never applies: the indent level fix is 0.
        let indent_level_fix = usize::from(tree.kind(child) == VALUE_PARAMETER);
        let indent_level = self.indent_config.indent_level_from(tree.kt_indent_without_newline(list)) + indent_level_fix;
        let mut s = String::from("\n");
        s.push_str(&self.indent_config.indent().repeat(indent_level));
        s
    }

    fn wrap_parameter_in_list(&self, ctx: &mut FileContext<'_>, list: NodeId, child: NodeId) {
        let tree = ctx.tree;
        match tree.kind(child) {
            LPAR => {
                if tree.parent(list).is_some_and(|p| tree.kind(p) == FUNCTION_TYPE) {
                    return;
                }
                if let Some(whitespace) = tree.kt_prev_leaf(list).filter(|l| tree.is_white_space_with_newline(*l)) {
                    emit_with_fix(ctx, list, tree.start(child), "Unnecessary newline before \"(\"", || {
                        vec![remove(tree, whitespace)]
                    });
                }
            }
            VALUE_PARAMETER | RPAR => {
                // aiming for
                // ... LPAR
                // <line indent + indentSize> VALUE_PARAMETER...
                // <line indent> RPAR
                let message =
                    if tree.kind(child) == VALUE_PARAMETER { "Parameter should start on a newline" } else { "Missing newline before \")\"" };
                match tree.kt_prev_leaf(child) {
                    // The current child is already wrapped to a new line. Checking and fixing the
                    // correct size of the indent is the responsibility of the IndentationRule.
                    Some(p) if tree.is_white_space_with_newline(p) => {}
                    // The current child needs to be wrapped to a newline.
                    Some(p) if tree.is_white_space(p) => {
                        emit_with_fix(ctx, list, tree.start(child), message, || {
                            vec![replace(tree, p, self.intended_indent(tree, list, child))]
                        });
                    }
                    // Insert a new whitespace element in order to wrap the current child to a new line.
                    _ => {
                        emit_with_fix(ctx, list, tree.start(child), message, || {
                            vec![insert_at(tree.start(child), self.intended_indent(tree, list, child))]
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn is_on_line_exceeding_max_line_length(&self, tree: &SyntaxTree, node: NodeId) -> bool {
        let stop_leaf =
            tree.kt_next_leaf_matching(node, |l| tree.is_white_space_with_newline(l)).and_then(|l| tree.kt_next_leaf(l));
        let leaves = tree.leaves_on_line(node);
        let mut line_content = String::new();
        for &l in tree.drop_trailing_eol_comment(&leaves) {
            if tree.kt_prev_leaf(l) == stop_leaf {
                break;
            }
            line_content.push_str(tree.node_text(l));
        }
        // `.substringAfter('\n').substringBefore('\n')`
        let after = match line_content.find('\n') {
            Some(i) => &line_content[i + 1..],
            None => &line_content[..],
        };
        let line = after.split('\n').next().unwrap_or("");
        utf16_len(line) > self.max_line_length
    }
}

fn is_function_type_with_non_empty_value_parameter_list(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.find_child(node, FUNCTION_TYPE)
        .and_then(|f| tree.find_child(f, VALUE_PARAMETER_LIST))
        .and_then(|l| tree.find_child(l, VALUE_PARAMETER))
        .is_some()
}

fn has_no_parameters(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.first_child(node).and_then(|f| tree.next_sibling(f)).is_some_and(|s| tree.kind(s) == RPAR)
}

fn is_part_of_function_literal(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.parent(node).is_some_and(|p| tree.kind(p) == FUNCTION_LITERAL)
}

fn is_part_of_function_literal_starting_on_same_line_as_closing_parenthesis_of_preceding_reference_expression(
    tree: &SyntaxTree,
    node: NodeId,
) -> bool {
    let start_of_function_literal = tree.first_child_leaf_or_self(node);
    tree.parent(node)
        .filter(|p| tree.kind(*p) == FUNCTION_LITERAL)
        .and_then(|p| tree.kt_prev_code_leaf(p))
        .filter(|l| tree.parent(*l).is_some_and(|p| tree.kind(p) == VALUE_ARGUMENT_LIST))
        .filter(|l| tree.parent(*l).and_then(|p| tree.parent(p)).is_some_and(|gp| tree.kind(gp) == CALL_EXPRESSION))
        .is_some_and(|l| {
            !tree
                .leaves_after(l)
                .take_while(|x| *x != start_of_function_literal)
                .any(|x| tree.is_white_space_with_newline(x))
        })
}

fn contains_annotated_parameter(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).filter(|c| tree.kind(*c) == VALUE_PARAMETER).any(|p| {
        tree.find_child(p, MODIFIER_LIST).is_some_and(|ml| tree.children(ml).any(|c| tree.kind(c) == ANNOTATION_ENTRY))
    })
}

/// `isPrecededByComment`: the leaf before the closest preceding non-whitespace leaf is a comment.
fn is_preceded_by_comment(tree: &SyntaxTree, node: NodeId) -> bool {
    let Some(prev) = tree.kt_prev_leaf_matching(node, |l| !tree.is_white_space(l)) else { return false };
    // In PSI a KDoc consists of leaves (the last one is KDOC_END, preceded by other KDoc
    // leaves), so a KDoc directly before the list always counts as a preceding comment.
    if tree.kind(prev) == DOC_COMMENT {
        return true;
    }
    tree.kt_prev_leaf(prev).is_some_and(|l| tree.is_part_of_comment(l))
}


#[cfg(test)]
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ParameterListWrappingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ParameterListWrapping";

/// Given a class with parameters on multiple lines then put each parameter and closing parenthesis on a separate line
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn given_a_class_with_parameters_on_multiple_lines_then_put_each_parameter_and_closing_parent() {
    let code = r#"class ClassA(paramA: String, paramB: String,
             paramC: String)"#;
    let formattedcode = r#"class ClassA(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 14, "Parameter should start on a newline"),
        (1, 30, "Parameter should start on a newline"),
        (2, 28, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line class header which exceeds the maximum line length
#[test]
fn given_a_single_line_class_header_which_exceeds_the_maximum_line_length() {
    let code = r#"// Max line length marker:                                #
class ClassA(paramA: String, paramB: String, paramC: String)"#;
    let formattedcode = r#"// Max line length marker:                                #
class ClassA(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 14, "Parameter should start on a newline"),
        (2, 30, "Parameter should start on a newline"),
        (2, 46, "Parameter should start on a newline"),
        (2, 60, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a class header with a very long name and without parameters which exceeds the maximum line length then do not change the class header
#[test]
fn given_a_class_header_with_a_very_long_name_and_without_parameters_which_exceeds_the_maximu() {
    let code = r#"// Max line length marker:    #
class ClassAWithALoooooongName()"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Given a single line class header with parameters which is formatted correctly then do not change the class header
#[test]
fn given_a_single_line_class_header_with_parameters_which_is_formatted_correctly_then_do_not() {
    let code = r#"class ClassA(paramA: String, paramB: String, paramC: String)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline class header with parameters which is formatted correctly then do not change the class header
#[test]
fn given_a_multiline_class_header_with_parameters_which_is_formatted_correctly_then_do_not_ch() {
    let code = r#"class ClassA(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline function with parameters then start each parameter and closing parenthesis on a separate line
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn given_a_multiline_function_with_parameters_then_start_each_parameter_and_closing_parenthes() {
    let code = r#"fun f(a: Any,
      b: Any,
      c: Any) {
}"#;
    let formattedcode = r#"fun f(
    a: Any,
    b: Any,
    c: Any
) {
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 7, "Parameter should start on a newline"),
        (3, 13, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a multiline function with parameters where some parameters are on the same line then start each parameter and closing parenthesis on a separate line
#[test]
fn given_a_multiline_function_with_parameters_where_some_parameters_are_on_the_same_line_then() {
    let code = r#"fun f(
    a: Any,
    b: Any, c: Any
)"#;
    let formattedcode = r#"fun f(
    a: Any,
    b: Any,
    c: Any
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(3, 13, "Parameter should start on a newline")]);
    t.assert_formatted(formattedcode);
}

/// Given a single line function which exceeds the maximum line length then start each parameter and the closing parenthesis on a separate line
#[test]
fn given_a_single_line_function_which_exceeds_the_maximum_line_length_then_start_each_paramet() {
    let code = r#"// Max line length marker:   #
fun f(a: Any, b: Any, c: Any) {
}"#;
    let formattedcode = r#"// Max line length marker:   #
fun f(
    a: Any,
    b: Any,
    c: Any
) {
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 7, "Parameter should start on a newline"),
        (2, 15, "Parameter should start on a newline"),
        (2, 23, "Parameter should start on a newline"),
        (2, 29, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function literal having a multiline parameter list and the first parameter starts on same line as LBRACE > Given ktlint_official code style then reformat
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_a_function_literal_having_a_multiline_parameter_list_and_the_first_parameter_starts() {
    let code = r#"val fieldExample =
    LongNameClass { paramA,
                    paramB,
                    paramC ->
        ClassB(paramA, paramB, paramC)
    }"#;
    let formattedcode = r#"val fieldExample =
    LongNameClass {
        paramA,
        paramB,
        paramC ->
        ClassB(paramA, paramB, paramC)
    }"#;
    // TODO(port): statement
    // | parameterListWrappingRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to ktlint_official)
    // TODO(port): statement
    // | .isFormattedAs(formattedCode)
}

/// Given a function literal having a multiline parameter list and the first parameter starts on same line as LBRACE > Given another code style than ktlint_official then do not reformat
#[test]
fn given_a_function_literal_having_a_multiline_parameter_list_and_the_first_parameter_starts_2() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let code = r#"val fieldExample =
    LongNameClass { paramA,
                    paramB,
                    paramC ->
        ClassB(paramA, paramB, paramC)
    }"#;
        let t = lint(ID, code).code_style("android_studio");
        t.assert_no_violations();
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let code = r#"val fieldExample =
    LongNameClass { paramA,
                    paramB,
                    paramC ->
        ClassB(paramA, paramB, paramC)
    }"#;
        let t = lint(ID, code).code_style("intellij_idea");
        t.assert_no_violations();
    }
}

/// Given a multiline reference expression with trailing lambda having a multiline parameter list and the first parameter starts on same line as LBRACE
#[test]
fn given_a_multiline_reference_expression_with_trailing_lambda_having_a_multiline_parameter_l() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let code = r#"val foo =
    bar(
        Any(),
        Any()
    ) { a,
        b
        ->
        foobar()
    }"#;
        let t = lint(ID, code).code_style("android_studio");
        t.assert_no_violations();
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let code = r#"val foo =
    bar(
        Any(),
        Any()
    ) { a,
        b
        ->
        foobar()
    }"#;
        let t = lint(ID, code).code_style("intellij_idea");
        t.assert_no_violations();
    }
    {
    // codeStyleValue = 'CODESTYLE:ktlint_official'
        let code = r#"val foo =
    bar(
        Any(),
        Any()
    ) { a,
        b
        ->
        foobar()
    }"#;
        let t = lint(ID, code).code_style("ktlint_official");
        t.assert_no_violations();
    }
}

/// Given a function with annotated parameters then start each parameter on a separate line but preserve spacing between annotation and parameter name
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn given_a_function_with_annotated_parameters_then_start_each_parameter_on_a_separate_line_bu() {
    let code = r#"// Max line length marker:    #
class A {
    fun f(@Annotation
          a: Any,
          b: Any,
          @Annotation
          c: Any, @Annotation d: Any) {
    }
}"#;
    let formattedcode = r#"// Max line length marker:    #
class A {
    fun f(
        @Annotation
        a: Any,
        b: Any,
        @Annotation
        c: Any,
        @Annotation d: Any
    ) {
    }
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 11, "Parameter should start on a newline"),
        (7, 19, "Parameter should start on a newline"),
        (7, 37, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a multiline function signature with each parameter, except first, and closing parenthesis on separate lines then reformat properly
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn given_a_multiline_function_signature_with_each_parameter_except_first_and_closing_parenthe() {
    let code = r#"class A {
    fun f(a: Any,
          b: Any,
          c: Any
       ) {
    }
}"#;
    let formattedcode = r#"class A {
    fun f(
        a: Any,
        b: Any,
        c: Any
    ) {
    }
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 11, "Parameter should start on a newline")]);
    t.assert_formatted(formattedcode);
}

/// Given a multiline function with nested declarations then format each parameter and closing parenthesis on a separate line
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn given_a_multiline_function_with_nested_declarations_then_format_each_parameter_and_closing() {
    let code = r#"fun visit(
    node: ASTNode,
        autoCorrect: Boolean,
    emit: (offset: Int, errorMessage: String,
    canBeAutoCorrected: Boolean) -> Unit) {}"#;
    let formattedcode = r#"fun visit(
    node: ASTNode,
    autoCorrect: Boolean,
    emit: (
        offset: Int,
        errorMessage: String,
        canBeAutoCorrected: Boolean
    ) -> Unit
) {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 12, "Parameter should start on a newline"),
        (4, 25, "Parameter should start on a newline"),
        (5, 32, "Missing newline before \")\""),
        (5, 41, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line function with nested declarations which exceeds the maximum line length then format each parameter and closing parenthesis on a separate line
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn given_a_single_line_function_with_nested_declarations_which_exceeds_the_maximum_line_lengt() {
    let code = r#"// Max line length marker:                                                      #
fun visit(node: ASTNode, autoCorrect: Boolean, emit: (offset: Int, errorMessage: String, canBeAutoCorrected: Boolean) -> Unit) {}"#;
    let formattedcode = r#"// Max line length marker:                                                      #
fun visit(
    node: ASTNode,
    autoCorrect: Boolean,
    emit: (
        offset: Int,
        errorMessage: String,
        canBeAutoCorrected: Boolean
    ) -> Unit
) {}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 11, "Parameter should start on a newline"),
        (2, 26, "Parameter should start on a newline"),
        (2, 48, "Parameter should start on a newline"),
        (2, 55, "Parameter should start on a newline"),
        (2, 68, "Parameter should start on a newline"),
        (2, 90, "Parameter should start on a newline"),
        (2, 117, "Missing newline before \")\""),
        (2, 126, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a function with nested declarations which is formatted correct then do not change the function signature
#[test]
fn given_a_function_with_nested_declarations_which_is_formatted_correct_then_do_not_change_th() {
    let code = r#"fun visit(
    node: ASTNode,
    autoCorrect: Boolean,
    emit: (offset: Int, errorMessage: String, canBeAutoCorrected: Boolean) -> Unit
) {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// testCommentsAreIgnored
#[test]
fn testcommentsareignored() {
    let code = r#"data class A(
    /*
     * comment
     */
    //
    var v: String
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class declaration with a dangling opening parenthesis
#[test]
fn given_a_class_declaration_with_a_dangling_opening_parenthesis() {
    let code = r#"class ClassA
(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let formattedcode = r#"class ClassA(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "Unnecessary newline before \"(\"")]);
    t.assert_formatted(formattedcode);
}

/// Given a function declaration with a dangling opening parenthesis
#[test]
fn given_a_function_declaration_with_a_dangling_opening_parenthesis() {
    let code = r#"fun doSomething
(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let formattedcode = r#"fun doSomething(
    paramA: String,
    paramB: String,
    paramC: String
)"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "Unnecessary newline before \"(\"")]);
    t.assert_formatted(formattedcode);
}

/// Issue 680 - multiline type parameter list in function signature - indented correctly
#[test]
fn issue_680_multiline_type_parameter_list_in_function_signature_indented_correctly() {
    let code = r#"object TestCase {
    inline fun <
        T1,
        T2,
        T3> create(
        t1: T1,
        t2: T2,
        t3: T3
    ) {
        // do things
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a class with a multiline type parameter which is indented correctly then do not reformat
#[test]
fn given_a_class_with_a_multiline_type_parameter_which_is_indented_correctly_then_do_not_refo() {
    let code = r#"// https://github.com/pinterest/ktlint/issues/921
class ComposableLambda<
    P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13, P14, P15, P16,
    P17, P18, R>(
    val key: Int,
    private val tracked: Boolean,
    private val sourceInformation: String?
)
// https://github.com/pinterest/ktlint/issues/938
class GenericTypeWithALongLongALong1
class GenericTypeWithALongLongALong2
class GenericTypeWithALongLongALong3
class ViewModelWithALongLongLongLongLongLongLongLongName3<
    A : GenericTypeWithALongLongALong1,
    B : GenericTypeWithALongLongALong2,
    C : GenericTypeWithALongLongALong3
> constructor(
    parameterWithLongLongLongLongLongLongLongLongNameA: A,
    parameterWithLongLongLongLongLongLongLongLongNameB: B,
    parameterWithLongLongLongLongLongLongLongLongNameC: C
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// multiline type argument list in function signature
#[test]
fn multiline_type_argument_list_in_function_signature() {
    let code = r#"class Foo<A, B, C>

fun Foo<String, Boolean,
    Int>.bar(
    i: Int
) = apply {
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a multiline type argument list in a class property
#[test]
fn given_a_multiline_type_argument_list_in_a_class_property() {
    let code = r#"data class FooBar(
    public val fooBar: List<
        Foo,
        Bar
    >,
)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1255 - Given a variable declaration for nullable function type > Given a nullable function type for which the function type fits on a single line after wrapping the nullable type
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn issue_1255_given_a_variable_declaration_for_nullable_function_type_given_a_nullable_functi() {
    let code = r#"// Max line length marker:                  #
var foo1: ((bar1: Bar, bar2: Bar, bar3: Bar) -> Unit)? = null
var foo2: (
    (bar1: Bar, bar2: Bar, bar3: Bar) -> Unit
)? = null"#;
    let formattedcode = r#"// Max line length marker:                  #
var foo1: (
    (bar1: Bar, bar2: Bar, bar3: Bar) -> Unit
)? = null
var foo2: (
    (bar1: Bar, bar2: Bar, bar3: Bar) -> Unit
)? = null"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 12, "Expected new line before function type as it does not fit on a single line"),
        (2, 13, "Parameter should start on a newline"),
        (2, 24, "Parameter should start on a newline"),
        (2, 35, "Parameter should start on a newline"),
        (2, 44, "Missing newline before \")\""),
        (2, 53, "Expected new line after function type as it does not fit on a single line"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1255 - Given a variable declaration for nullable function type > Given a nullable function type for which the function type fits does not fit on a single line after wrapping the nullable type
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn issue_1255_given_a_variable_declaration_for_nullable_function_type_given_a_nullable_functi_2() {
    let code = r#"// Max line length marker:                #
var foo1: ((bar1: Bar, bar2: Bar, bar3: Bar) -> Unit)? = null
var foo2: (
    (bar1: Bar, bar2: Bar, bar3: Bar) -> Unit
)? = null"#;
    let formattedcode = r#"// Max line length marker:                #
var foo1: (
    (
        bar1: Bar,
        bar2: Bar,
        bar3: Bar
    ) -> Unit
)? = null
var foo2: (
    (
        bar1: Bar,
        bar2: Bar,
        bar3: Bar
    ) -> Unit
)? = null"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (2, 12, "Expected new line before function type as it does not fit on a single line"),
        (2, 13, "Parameter should start on a newline"),
        (2, 24, "Parameter should start on a newline"),
        (2, 35, "Parameter should start on a newline"),
        (2, 44, "Missing newline before \")\""),
        (2, 53, "Expected new line after function type as it does not fit on a single line"),
        (4, 6, "Parameter should start on a newline"),
        (4, 17, "Parameter should start on a newline"),
        (4, 28, "Parameter should start on a newline"),
        (4, 37, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 1255 - Given a variable declaration for nullable function type > Given a function containing a nullable function type for which the function type fits does not fit on a single line after wrapping the nullable type
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn issue_1255_given_a_variable_declaration_for_nullable_function_type_given_a_function_contai() {
    let code = r#"// Max line length marker:                      #
fun foo() {
    var changesListener: ((bar1: Bar, bar2: Bar, bar3: Bar) -> Unit)? = null
}"#;
    let formattedcode = r#"// Max line length marker:                      #
fun foo() {
    var changesListener: (
        (bar1: Bar, bar2: Bar, bar3: Bar) -> Unit
    )? = null
}"#;
    let t = lint(ID, code).set_max_line_length();
    t.assert_violations(&[
        (3, 27, "Expected new line before function type as it does not fit on a single line"),
        (3, 28, "Parameter should start on a newline"),
        (3, 39, "Parameter should start on a newline"),
        (3, 50, "Parameter should start on a newline"),
        (3, 59, "Missing newline before \")\""),
        (3, 68, "Expected new line after function type as it does not fit on a single line"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line function signature with an annotated parameter > Given ktlint_official code style
#[test]
fn given_a_single_line_function_signature_with_an_annotated_parameter_given_ktlint_official_c() {
    let code = r#"fun foo(a: Int, @Bar bar: String, b: Int) = "some-result""#;
    let formattedcode = r#"fun foo(
    a: Int,
    @Bar bar: String,
    b: Int
) = "some-result""#;
    let t = lint(ID, code).code_style("ktlint_official");
    t.assert_violations(&[
        (1, 9, "Parameter should start on a newline"),
        (1, 17, "Parameter should start on a newline"),
        (1, 35, "Parameter should start on a newline"),
        (1, 41, "Missing newline before \")\""),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a single line function signature with an annotated parameter > Given non-ktlint_official code style
#[test]
fn given_a_single_line_function_signature_with_an_annotated_parameter_given_non_ktlint_offici() {
    {
    // codeStyle = 'CODESTYLE:android_studio'
        let code = r#"fun foo(a: Int, @Bar bar: String, b: Int) = "some-result""#;
        let t = lint(ID, code).code_style("android_studio");
        t.assert_no_violations();
    }
    {
    // codeStyle = 'CODESTYLE:intellij_idea'
        let code = r#"fun foo(a: Int, @Bar bar: String, b: Int) = "some-result""#;
        let t = lint(ID, code).code_style("intellij_idea");
        t.assert_no_violations();
    }
}

/// Issue 2450 - Given a variable declaration for a function type followed by an EOL comment that causes the max line length to be exceeded, then only report a violation via max-line-length rule
#[test]
fn issue_2450_given_a_variable_declaration_for_a_function_type_followed_by_an_eol_comment_tha() {
    let code = r#"// Max line length marker:                                 #
val fooooo: ((bar1: Bar, bar2: Bar, bar3: Bar) -> Unit) = {} // some comment
var foo: ((bar1: Bar, bar2: Bar, bar3: Bar) -> Unit)? = null // some comment"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationsForAdditionalRule(...)
    let t = lint(ID, code).set_max_line_length();
    t.assert_no_violations();
}

/// Issue 2535 - Given a class with a KDoc on the primary constructor instead of on the class name
#[test]
#[ignore = "autocorrect output differs (ktlint re-indents in later format passes)"]
fn issue_2535_given_a_class_with_a_kdoc_on_the_primary_constructor_instead_of_on_the_class_na() {
    let code = r#"class ClassA
    /**
     * some comment
     */(paramA: String)"#;
    let formattedcode = r#"class ClassA
/**
 * some comment
 */
(paramA: String)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 8, "Parameter list should not be preceded by a comment"),
    ]);
    t.assert_formatted(formattedcode);
}

}
