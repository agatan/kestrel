//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnnecessaryParentheses.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Includes a port of `KtPsiUtil.areParenthesesUseless` / `areParenthesesNecessary` /
//! `getPriority` and `BinaryOperationPrecedence` from the Kotlin compiler (Copyright JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part2::psi_children;
use crate::config::Config;
use crate::psi::{is_declaration, is_expression, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryParentheses",
            rule_set: "style",
            description: "Unnecessary parentheses don't add any value to the code and should be removed.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UnnecessaryParentheses {
                meta: meta.clone(),
                allow_for_unclear_precedence: config.bool_or("allowForUnclearPrecedence", false),
            })
        },
    }
}

struct UnnecessaryParentheses {
    meta: RuleMeta,
    allow_for_unclear_precedence: bool,
}

impl Rule for UnnecessaryParentheses {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &expression in ctx.nodes(PARENTHESIZED) {
            let Some(inner) = t.first_expression_child(expression) else { continue };
            let Some(parent) = t.parent(expression) else { continue };
            if t.kind(parent) == DELEGATED_SUPER_TYPE_ENTRY {
                continue;
            }
            if are_parentheses_necessary(t, inner, expression, parent) {
                continue;
            }
            if self.allow_for_unclear_precedence
                && (is_binary_operation_precedence_unclear_with_parent(t, inner)
                    || is_unary_operation_precedence_unclear(t, expression, inner, parent)
                    || is_float_without_integer_part_around_range(t, expression, inner, parent))
            {
                continue;
            }
            let replacement = deparenthesize(t, expression).map_or("null", |e| t.node_text(e));
            let message =
                format!("Parentheses in {} are unnecessary and can be replaced with: {replacement}", t.node_text(expression));
            ctx.report(expression, message);
        }
    }
}

/// `KtPsiUtil.deparenthesize` (null when a wrapper has no base expression).
fn deparenthesize(t: &SyntaxTree, mut expr: NodeId) -> Option<NodeId> {
    loop {
        let base = match t.kind(expr) {
            ANNOTATED_EXPRESSION | LABELED_EXPRESSION => t.last_expression_child(expr),
            PARENTHESIZED => t.first_expression_child(expr),
            _ => return Some(expr),
        };
        expr = base?;
    }
}

// ------------------------------------------------------------------ detekt precedence helpers

/// `BinaryOperationPrecedence` levels used by detekt's unclear-precedence mapping.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Precedence {
    As,
    Multiplicative,
    Additive,
    Range,
    Infix,
    Elvis,
    InOrIs,
    Comparison,
    Equality,
    Conjunction,
    Disjunction,
    Assignment,
}

/// `BinaryOperationPrecedence.TOKEN_TO_BINARY_PRECEDENCE_MAP`.
fn binary_precedence(op: SyntaxKind) -> Option<Precedence> {
    use Precedence::*;
    Some(match op {
        AS_KEYWORD | AS_SAFE => As,
        MUL | DIV | PERC => Multiplicative,
        PLUS | MINUS => Additive,
        RANGE | RANGE_UNTIL => Range,
        IDENTIFIER => Infix,
        ELVIS => Elvis,
        IN_KEYWORD | NOT_IN | IS_KEYWORD | NOT_IS => InOrIs,
        LT | GT | LTEQ | GTEQ => Comparison,
        EQEQ | EXCLEQ | EQEQEQ | EXCLEQEQEQ => Equality,
        ANDAND => Conjunction,
        OROR => Disjunction,
        EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ => Assignment,
        _ => return None,
    })
}

/// detekt's `childToUnclearPrecedenceParentsMapping`.
fn is_unclear_precedence(child: Precedence, parent: Precedence) -> bool {
    use Precedence::*;
    match child {
        Elvis => matches!(parent, Equality | Comparison | InOrIs),
        Infix => matches!(parent, Elvis | Infix),
        Multiplicative => matches!(parent, Additive | Range | Elvis),
        Additive => matches!(parent, Range | Elvis),
        Conjunction => parent == Disjunction,
        _ => false,
    }
}

fn is_assignment(op: SyntaxKind) -> bool {
    matches!(op, EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ)
}

/// detekt `PsiElement.binaryOp()`.
fn binary_op(t: &SyntaxTree, element: NodeId) -> Option<SyntaxKind> {
    match t.kind(element) {
        BINARY_EXPRESSION => t.operation_token(element).filter(|op| !is_assignment(*op)),
        BINARY_WITH_TYPE | IS_EXPRESSION => t.operation_token(element),
        _ => None,
    }
}

fn is_binary_operation_precedence_unclear_with_parent(t: &SyntaxTree, inner: NodeId) -> bool {
    let Some(inner_op) = binary_op(t, inner) else { return false };
    // `firstNonParenParent()`
    let Some(outer) = t.ancestors(inner).find(|a| t.kind(*a) != PARENTHESIZED) else { return false };
    let Some(outer_op) = binary_op(t, outer) else { return false };
    match (binary_precedence(inner_op), binary_precedence(outer_op)) {
        (Some(child), Some(parent)) => is_unclear_precedence(child, parent),
        _ => false,
    }
}

fn is_constant(kind: SyntaxKind) -> bool {
    matches!(kind, INTEGER_CONSTANT | FLOAT_CONSTANT | BOOLEAN_CONSTANT | CHARACTER_CONSTANT | NULL)
}

fn is_unary_operation_precedence_unclear(t: &SyntaxTree, _expression: NodeId, inner: NodeId, parent: NodeId) -> bool {
    if t.kind(parent) != PREFIX_EXPRESSION {
        return false;
    }
    let op = t.operation_token(parent);
    if matches!(op, Some(PLUSPLUS | MINUSMINUS))
        && t.kind(inner) == DOT_QUALIFIED_EXPRESSION
        && t.receiver_expression(inner).is_some_and(|r| is_constant(t.kind(r)))
    {
        return false;
    }
    matches!(op, Some(PLUS | MINUS | EXCL | PLUSPLUS | MINUSMINUS))
}

fn is_float_without_integer_part_around_range(t: &SyntaxTree, expression: NodeId, inner: NodeId, parent: NodeId) -> bool {
    t.kind(parent) == BINARY_EXPRESSION
        && t.operation_token(parent) == Some(RANGE)
        && t.kind(inner) == FLOAT_CONSTANT
        && t.binary_right(parent) == Some(expression)
        && t.node_text(inner).starts_with('.')
}

// ------------------------------------------------------------------ KtPsiUtil port

const MAX_PRIORITY: i32 = 15;

/// `KtStatementExpression` implementors.
fn is_statement_expression(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        BLOCK | BREAK | CONTINUE | FOR | WHILE | DO_WHILE | RETURN | THROW | SUPER_EXPRESSION | FINALLY | CLASS_INITIALIZER | SCRIPT_INITIALIZER
    ) || crate::psi::is_named_declaration(kind)
}

/// Whether a node of `kind` is a `KtExpression` (declarations are expressions in PSI).
fn is_kt_expression(kind: SyntaxKind) -> bool {
    is_expression(kind) || is_declaration(kind) || kind == SCRIPT
}

/// `KtPsiUtil.getOperation`.
fn get_operation(t: &SyntaxTree, expression: NodeId) -> Option<SyntaxKind> {
    match t.kind(expression) {
        DOT_QUALIFIED_EXPRESSION => Some(DOT),
        SAFE_ACCESS_EXPRESSION => Some(SAFE_ACCESS),
        BINARY_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION | BINARY_WITH_TYPE | IS_EXPRESSION => t.operation_token(expression),
        _ => None,
    }
}

/// `KtPsiUtil.getPriority`.
fn get_priority(t: &SyntaxTree, expression: NodeId) -> i32 {
    let kind = t.kind(expression);
    match kind {
        SUPER_EXPRESSION => return MAX_PRIORITY,
        POSTFIX_EXPRESSION | DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | CALL_EXPRESSION | ARRAY_ACCESS_EXPRESSION
        | CALLABLE_REFERENCE_EXPRESSION | CLASS_LITERAL_EXPRESSION => return MAX_PRIORITY - 1,
        PREFIX_EXPRESSION | LABELED_EXPRESSION | IF => return MAX_PRIORITY - 2,
        _ => {}
    }
    if let Some(p) = get_operation(t, expression).and_then(binary_precedence) {
        return (MAX_PRIORITY - 3) - p as i32;
    }
    if is_declaration(kind) || kind == SCRIPT || is_statement_expression(kind) {
        return 0;
    }
    MAX_PRIORITY
}

/// `KtPsiUtil.areParenthesesNecessary(innerExpression, currentInner, parentElement)`.
fn are_parentheses_necessary(t: &SyntaxTree, inner: NodeId, current_inner: NodeId, parent: NodeId) -> bool {
    let inner_kind = t.kind(inner);
    let parent_kind = t.kind(parent);
    if parent_kind == DELEGATED_SUPER_TYPE_ENTRY {
        return true;
    }
    if parent_kind == PARENTHESIZED || inner_kind == PARENTHESIZED {
        return false;
    }
    if parent_kind == PACKAGE_DIRECTIVE {
        return false;
    }
    if parent_kind == WHEN || inner_kind == WHEN {
        return false;
    }
    if parent_kind == COLLECTION_LITERAL_EXPRESSION {
        return false;
    }

    if inner_kind == IF {
        if matches!(parent_kind, DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) {
            return true;
        }
        let current_end = t.node(current_inner).end;
        let mut current = Some(parent);
        while let Some(c) = current {
            let k = t.kind(c);
            if k == BLOCK || is_declaration(k) || is_statement_expression(k) || k == KT_FILE || k == SCRIPT {
                break;
            }
            if t.node(c).end != current_end {
                // If the current expression is "guarded" by parentheses, no extra ones are needed.
                return k != PARENTHESIZED && k != VALUE_ARGUMENT_LIST;
            }
            current = t.parent(c);
        }
    }

    if inner_kind == LAMBDA_EXPRESSION {
        let mut prev = t.prev_sibling(current_inner);
        while let Some(p) = prev.filter(|p| t.kind(*p).is_trivia()) {
            prev = t.prev_sibling(p);
        }
        if prev.is_some_and(|p| end_with_parenthesis_or_call_expression(t, p)) {
            return true;
        }
    }

    if parent_kind == CALL_EXPRESSION && t.callee_expression(parent) == Some(current_inner) {
        let mut target = inner;
        if inner_kind == DOT_QUALIFIED_EXPRESSION {
            if let Some(selector) = t.selector_expression(inner) {
                target = selector;
            }
        }
        let target_kind = t.kind(target);
        // `KtSimpleNameExpression`
        if matches!(target_kind, REFERENCE_EXPRESSION | OPERATION_REFERENCE | LABEL | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION) {
            return false;
        }
        // `getQualifiedExpressionForSelector() != null`
        let is_selector = t.parent(parent).is_some_and(|q| {
            matches!(t.kind(q), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.selector_expression(q) == Some(parent)
        });
        if is_selector {
            return true;
        }
        if target_kind == CALL_EXPRESSION && t.value_argument_list(parent).is_none() {
            return true;
        }
        return !(matches!(target_kind, THIS_EXPRESSION | ARRAY_ACCESS_EXPRESSION | STRING_TEMPLATE | CALL_EXPRESSION)
            || is_constant(target_kind));
    }

    if parent_kind == VALUE_ARGUMENT {
        // a(___, d > (e + f)) => a((b < c), d > (e + f)) to prevent parsing < c, d > as type argument list
        let next_arg = std::iter::successors(t.next_sibling(parent), |s| t.next_sibling(*s)).find(|s| t.kind(*s) == VALUE_ARGUMENT);
        let next_expression = next_arg.and_then(|a| t.argument_expression(a));
        if inner_kind == BINARY_EXPRESSION
            && t.operation_token(inner) == Some(LT)
            && next_expression.is_some_and(|e| t.kind(e) == BINARY_EXPRESSION && t.operation_token(e) == Some(GT))
        {
            return true;
        }
    }

    let inner_operation = get_operation(t, inner);

    if inner_kind == BINARY_EXPRESSION {
        // '(x operator return [...]) operator ...' case
        if parent_kind == BINARY_EXPRESSION && t.binary_right(inner).is_some_and(|r| t.kind(r) == RETURN) {
            return true;
        }
        // '(x operator y)' case
        let is_non_control_container = matches!(parent_kind, CONDITION | LOOP_RANGE | LABEL_QUALIFIER | INDICES);
        if inner_operation != Some(ELVIS)
            && !matches!(parent_kind, VALUE_ARGUMENT | VALUE_PARAMETER | LONG_STRING_TEMPLATE_ENTRY)
            && !is_non_control_container
            && is_keep_binary_expression_parenthesized(t, inner)
        {
            return true;
        }
    }

    if !is_kt_expression(parent_kind) {
        return false;
    }

    let parent_operation = get_operation(t, parent);

    // 'return (@label{...})' case
    if parent_kind == RETURN && matches!(inner_kind, LABELED_EXPRESSION | ANNOTATED_EXPRESSION) {
        return true;
    }

    // '(x: Int) < y' case
    if inner_kind == BINARY_WITH_TYPE && parent_operation == Some(LT) {
        return true;
    }

    if parent_kind == LABELED_EXPRESSION {
        return false;
    }

    let is_right_of_parent = || t.binary_right(parent) == Some(current_inner);

    // 'x ?: ...' case
    if parent_kind == BINARY_EXPRESSION && parent_operation == Some(ELVIS) && inner_kind != BINARY_EXPRESSION && is_right_of_parent() {
        return false;
    }

    // 'x = fun {}' case
    if parent_kind == BINARY_EXPRESSION && parent_operation == Some(EQ) && inner_kind == FUN && is_right_of_parent() {
        return false;
    }

    let inner_priority = get_priority(t, inner);
    let parent_priority = get_priority(t, parent);

    if inner_priority == parent_priority {
        if parent_kind == BINARY_EXPRESSION {
            if matches!(inner_operation, Some(ANDAND | OROR)) {
                return false;
            }
            return is_right_of_parent();
        }

        if parent_kind == PREFIX_EXPRESSION && inner_kind == PREFIX_EXPRESSION {
            // +(++x) or +(+x) case
            if parent_operation == Some(PLUS) {
                return matches!(inner_operation, Some(PLUS | PLUSPLUS));
            }
            // -(--x) or -(-x) case
            if parent_operation == Some(MINUS) {
                return matches!(inner_operation, Some(MINUS | MINUSMINUS));
            }
        }
        return false;
    }

    inner_priority < parent_priority
}

/// `KtPsiUtil.endWithParenthesisOrCallExpression` (`getChildren()` are composite children).
fn end_with_parenthesis_or_call_expression(t: &SyntaxTree, element: NodeId) -> bool {
    if t.node_text(element).ends_with(')') || t.kind(element) == CALL_EXPRESSION {
        return true;
    }
    match psi_children(t, element).last() {
        Some(last) => end_with_parenthesis_or_call_expression(t, last),
        None => false,
    }
}

/// `KtPsiUtil.isKeepBinaryExpressionParenthesized`: a line break before the operation (in this
/// or a nested binary operand).
fn is_keep_binary_expression_parenthesized(t: &SyntaxTree, expression: NodeId) -> bool {
    for c in t.children(expression) {
        match t.kind(c) {
            WHITE_SPACE if t.node_text(c).contains('\n') => return true,
            OPERATION_REFERENCE => break,
            _ => {}
        }
    }
    let nested = |side: Option<NodeId>| side.is_some_and(|s| t.kind(s) == BINARY_EXPRESSION && is_keep_binary_expression_parenthesized(t, s));
    nested(t.binary_right(expression)) || nested(t.binary_left(expression))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnnecessaryParenthesesSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    fn count(allow: bool, code: &str) -> usize {
        lint_with(super::provider(), &format!("allowForUnclearPrecedence: {allow}"), &trim_indent(code)).len()
    }

    /// Runs `check` for both test cases (`allowForUnclearPrecedence` false and true).
    fn cases(check: impl Fn(bool)) {
        check(false);
        check(true);
    }

    #[test]
    fn with_unnecessary_parentheses_on_val_assignment() {
        cases(|a| assert_eq!(count(a, "val local = (5)"), 1));
    }

    #[test]
    fn with_unnecessary_parentheses_on_val_assignment_operation() {
        cases(|a| assert_eq!(count(a, "val local = (5 + 3)"), 1));
    }

    #[test]
    fn with_unnecessary_parentheses_on_function_call() {
        cases(|a| assert_eq!(count(a, "val local = 3.plus((5))"), 1));
    }

    #[test]
    fn message() {
        let findings = lint_with(super::provider(), "", "val local = (5 + 3)");
        assert_eq!(messages(&findings), vec!["Parentheses in (5 + 3) are unnecessary and can be replaced with: 5 + 3"]);
    }

    #[test]
    fn unnecessary_parentheses_in_other_parentheses() {
        let code = r#"
            fun x(a: String, b: String) {
                if ((a == b)) {
                    println("Test")
                }
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 1));
    }

    #[test]
    fn does_not_report_unnecessary_parentheses_around_lambdas() {
        let code = r#"
            fun function (a: (input: String) -> Unit) {
                a.invoke("TEST")
            }

            fun test() {
                function({ input -> println(input) })
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn doesnt_report_function_calls_containing_lambdas_and_other_parameters() {
        let code = r#"
            fun function (integer: Int, a: (input: String) -> Unit) {
                a.invoke("TEST")
            }

            fun test() {
                function(1, { input -> println(input) })
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn does_not_report_unnecessary_parentheses_when_assigning_a_lambda_to_a_val() {
        let code = r#"
            fun f() {
                instance.copy(value = { false })
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn does_not_report_well_behaved_parentheses() {
        let code = r#"
            fun x(a: String, b: String) {
                if (a == b) {
                    println("Test")
                }
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn does_not_report_well_behaved_parentheses_in_super_constructors() {
        let code = r#"
            class TestSpek : SubjectSpek({
                describe("a simple test") {
                    it("should do something") {
                    }
                }
            })
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn does_not_report_well_behaved_parentheses_in_constructors() {
        let code = r#"
            class TestSpek({
                describe("a simple test") {
                    it("should do something") {
                    }
                }
            })
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn should_not_report_lambdas_within_super_constructor_calls() {
        let code = r#"
            class Clazz(
                private val func: (X, Y) -> Z
            ) {
                constructor() : this({ first, second -> true })
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn should_not_report_call_to_function_with_two_lambda_parameters_with_one_as_block_body() {
        let code = r#"
            class Clazz {
                fun test(first: (Int) -> Unit, second: (Int) -> Unit) {
                    first(1)
                    second(2)
                }

                fun call() {
                    test({ println(it) }) { println(it) }
                }
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn should_not_report_call_to_function_with_two_lambda_parameters() {
        let code = r#"
            class Clazz {
                fun test(first: (Int) -> Unit, second: (Int) -> Unit) {
                    first(1)
                    second(2)
                }

                fun call() {
                    test({ println(it) }, { println(it) })
                }
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn should_not_report_call_to_function_with_multiple_lambdas_as_parameters_but_also_other_parameters() {
        let code = r#"
            class Clazz {
                fun test(text: String, first: () -> Unit, second: () -> Unit) {
                    first()
                    second()
                }

                fun call() {
                    test("hello", { println(it) }) { println(it) }
                }
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn should_not_report_interface_delegation_with_parenthesis_3851() {
        let code = r#"
            class Clazz: Comparable<String> by ("hello".filter { it != 'l' })
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn numeric_expressions_when_precedence_is_unclear() {
        let code = r#"
            val a1 = (1 * 2) + 3
            val a2 = (1 / 2) + 3
            val a3 = (1 % 2) + 3

            val b1 = 3 + (1 * 2)
            val b2 = 3 + (1 / 2)
            val b3 = 3 + (1 % 2)

            val c = (4 + 5) * 3 // parens required
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 6 }));
    }

    #[test]
    fn numeric_expressions_when_precedence_is_clear() {
        let code = r#"
            val a1 = (1 + 2)
            val a2 = (1 * 2)
            val a3 = (1 + 2 * 3)
            val b1 = (1 + 2) + 3
            val b2 = (1 * 2) * 3
        "#;
        cases(|a| assert_eq!(count(a, code), 5));
    }

    #[test]
    fn boolean_expressions_when_precedence_is_unclear() {
        let code = r#"
            val a1 = (true && false) || false
            val a2 = (true && false) || (false && true) // 2 warnings when disallowed
            val b = false || (true && false)
            val c = (true || false) && false // parens required
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 4 }));
    }

    #[test]
    fn boolean_expressions_when_precedence_is_clear() {
        let code = r#"
            val a1 = (true && false)
            val a2 = (true || false)
            val a3 = (true && false || false)
            val b1 = (true && false) && false
            val b2 = (true || false) || false
        "#;
        cases(|a| assert_eq!(count(a, code), 5));
    }

    #[test]
    fn infix_operators_when_precedence_is_unclear() {
        let code = r#"
            val d = (true and false) or false
            val e = false or (true and false) // parens required
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 1 }));
    }

    #[test]
    fn elvis_operators_when_precedence_is_unclear() {
        let code = r#"
            val a1 = null ?: (1 to 2) // parens required
            val a2 = (null ?: 1) to 2

            val b1 = null ?: (1 == 2) // parens required
            val b2 = (null ?: 1) == 2

            val c1 = null ?: (1 > 2) // parens required
            val c2 = (null ?: 1) > 2

            val d1 = null ?: (1 in 2) // parens required
            val d2 = (null ?: 1) in 2

            val x: Int? = if (System.currentTimeMillis() % 2 == 1L) 1 else null
            val y = 10
            val e1 = (x ?: 0) + y // parens required
            val e2 = x ?: (0 + y)

            val f1 = (x ?: 0) * y // parens required
            val f2 = x ?: (0 * y)

        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 6 }));
    }

    #[test]
    fn elvis_and_to_operator_when_precedence_is_unclear_4495() {
        let code = r#"
            fun test() {
                val (adjustedFromItem, fromFragment) =
                    listOf(true to true)
                        .firstOrNull { (from, frag) -> from && frag }
                        ?: (null to null)
            }
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 1 }));
    }

    #[test]
    fn elvis_and_dic_operator_when_precedence_is_unclear_4495() {
        let code = r#"
            fun string(id: String) = 0f
            fun floatOrNull(id: String) = id.toFloatOrNull()
            fun test() {
                val index = 0
                val segments = intArrayOf()
                string("id") to (floatOrNull("progress") ?: (index.toFloat() / (segments.size - 1)))
                val progress = floatOrNull("progress") ?: (index.toFloat() / (segments.size - 1))
            }
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 2 }));
    }

    #[test]
    fn range_operator_when_precedence_is_unclear() {
        let code = r#"
            val a = (1 - 2)..(3 + 4)
            val b = (1 / 2)..(3 * 4)
            val c = (1 ?: 2)..(3 ?: 4) // parens required
            val d = (1 to 2)..(3 to 4) // parens required
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 4 }));
    }

    #[test]
    fn integer_literal_range_operator() {
        let code = r#"
            val a = (1)..(2)
            val b = (1)..<(2)
        "#;
        cases(|a| assert_eq!(count(a, code), 4));
    }

    #[test]
    fn does_not_report_unary_operator_with_value_when_precedence_is_clear() {
        let code = r#"
            class Foo(val value: Int) {
              operator fun unaryMinus() = Foo(value * -value)
              operator fun unaryPlus() = Foo(value * -value)
            }

            val Int.foo: Foo get() = Foo(value = this)

            fun test() {
                val a = -2.foo
                val b = (-2).foo
                val c = +2.foo
                val d = (+2).foo

                val e = -2.foo.value.foo
                val f = (-2).foo.value.foo
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn unary_operator_with_value_when_precedence_is_unclear() {
        let code = r#"
            class Foo(val value: Int) {
              operator fun unaryMinus() = Foo(value * -value)
              operator fun unaryPlus() = Foo(value * -value)
            }

            val Int.foo: Foo get() = Foo(value = this)

            fun test() {
                val a = -(2.foo)
                val b = +(2.foo)

                val c = -(2.foo.value.foo)
                val d = +(2.foo.value.foo)
            }
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 4 }));
    }

    #[test]
    fn not_operator_with_value_when_precedence_is_clear() {
        let code = r#"
            class Bar(var value: Boolean) {
                operator fun not() = false
            }

            val Boolean.bar get() = Bar(false)

            fun test() {
                val someBool = false
                val a = !someBool.bar
                val b = (!someBool).bar
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn not_operator_with_value_when_precedence_is_unclear() {
        let code = r#"
            class Bar(var value: Boolean) {
                operator fun not() = false
            }

            val Boolean.bar get() = Bar(false)

            fun test() {
                val someBool = false
                val a = !(someBool.bar)
            }
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 1 }));
    }

    #[test]
    fn does_report_unnecessary_parens_in_case_of_constant_literal_when_using_inc_operator() {
        let code = r#"
            class Foo(var value: Int) {
                operator fun inc() = Foo(value + 1)
            }

            var Int.foo: Foo
                get() = Foo(value = this)
                set(value) {}

            fun test() {
                val violation = ++(2.foo)
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 1));
    }

    const INC_VIOLATIONS: &str = r#"
        class Foo(var value: Int) {
            operator fun inc() = Foo(value + 1)
        }

        var Int.foo: Foo
            get() = Foo(value = this)
            set(value) {}

        fun test() {
            var a = 2.foo
            val violation1 = ((++a).value)
            val violation2 = (++(a.value))
            val violation3 = ++((a.value))
        }
    "#;

    #[test]
    fn given_allow_for_unclear_precedence_allowed_does_report_unnecessary_outer_parens_in_case_of_inc_operator() {
        assert_eq!(count(true, INC_VIOLATIONS), 3);
    }

    #[test]
    fn given_allow_for_unclear_precedence_not_allowed_does_report_unnecessary_outer_and_clarifying_inner_parens() {
        assert_eq!(count(false, INC_VIOLATIONS), 5);
    }

    #[test]
    fn inc_operator_with_value_when_precedence_is_clear() {
        let code = r#"
            class Foo(var value: Int) {
                operator fun inc() = Foo(value + 1)
                operator fun dec() = Foo(value - 1)
            }

            var Int.foo: Foo
                get() = Foo(value = this)
                set(value) {}

            fun test() {
                var a = 2.foo
                val noViolations = ++a.value
                val noViolations1 = (++a).value
            }
        "#;
        cases(|a| assert_eq!(count(a, code), 0));
    }

    #[test]
    fn inc_operator_with_value_when_precedence_is_unclear() {
        let code = r#"
            class Foo(var value: Int) {
                operator fun inc() = Foo(value + 1)
                operator fun dec() = Foo(value - 1)
            }

            var Int.foo: Foo
                get() = Foo(value = this)
                set(value) {}

            fun test() {
                var a = 2.foo
                val b = ++(a.value)
                val c = ++(a.value.foo.value)
                val d = ++(a.value.foo)
            }
        "#;
        cases(|a| assert_eq!(count(a, code), if a { 0 } else { 3 }));
    }

    #[test]
    fn multiple_wrapping_parentheses() {
        let code = "val a = ((false || (((true && false)))))";
        cases(|a| assert_eq!(count(a, code), if a { 4 } else { 5 }));
    }

    #[test]
    fn float_literals_closed_range_without_integer_part_with_braces_on_the_right_side_7640() {
        cases(|a| assert_eq!(count(a, "val a = .1F..(.2F)"), if a { 0 } else { 1 }));
    }

    #[test]
    fn float_literals_closed_range_without_integer_part_with_braces_on_the_left_side() {
        cases(|a| assert_eq!(count(a, "val a = (.1F)..0.2F"), 1));
    }

    #[test]
    fn float_literals_open_range() {
        let code = r#"
            val a = .1F..<(.2F)
            val b = .1F..<(0.2F)
            val c = (.1F)..<.2F
            val d = (.1F)..<.2F
        "#;
        cases(|a| assert_eq!(count(a, code), 4));
    }

    #[test]
    fn double_literals_closed_range_without_integer_part() {
        cases(|a| assert_eq!(count(a, "val a = .1..(.2)"), if a { 0 } else { 1 }));
    }

    #[test]
    fn double_literals_open_range() {
        let code = r#"
            val a = .1..<(.2)
            val b = .1..<(0.2)
            val c = (.1)..<0.2
            val d = (0.1)..<0.2
        "#;
        cases(|a| assert_eq!(count(a, code), 4));
    }

    #[test]
    fn double_variable_open_range() {
        let code = r#"
            val a = 0.2
            val b = 0.3
            val range = (a)..(b)
        "#;
        cases(|a| assert_eq!(count(a, code), 2));
    }
}
