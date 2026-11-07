//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/UnnecessaryParenthesesBeforeTrailingLambdaRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper UnnecessaryParenthesesBeforeTrailingLambda.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryParenthesesBeforeTrailingLambda",
            rule_set: RULE_SET,
            description: "Ensures there are no unnecessary parentheses before a trailing lambda",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryParenthesesBeforeTrailingLambda { meta: meta.clone() }),
    }
}

struct UnnecessaryParenthesesBeforeTrailingLambda {
    meta: RuleMeta,
}

impl Rule for UnnecessaryParenthesesBeforeTrailingLambda {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(VALUE_ARGUMENT_LIST) {
            if is_empty_argument_list(tree, node)
                && tree.is_part_of(node, CALL_EXPRESSION)
                && is_not_preceded_by_call_expression_ending_with_lambda_argument(tree, node)
                && tree.next_code_sibling(node).is_some_and(|n| tree.kind(n) == LAMBDA_ARGUMENT)
                && tree.prev_code_sibling(node).is_none_or(|p| tree.kind(p) != CALL_EXPRESSION)
            {
                emit_with_fix(
                    ctx,
                    node,
                    tree.start(node),
                    "Empty parentheses in function call followed by lambda are unnecessary",
                    || vec![remove(tree, node)],
                );
            }
        }
    }
}

fn is_empty_argument_list(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.children(node).all(|c| matches!(tree.kind(c), LPAR | RPAR))
}

fn is_not_preceded_by_call_expression_ending_with_lambda_argument(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.prev_code_sibling(node)
        .filter(|p| tree.kind(*p) == CALL_EXPRESSION)
        .and_then(|p| tree.last_child(p))
        .filter(|c| tree.kind(*c) == LAMBDA_ARGUMENT)
        .and_then(|c| tree.last_child(c))
        .filter(|c| tree.kind(*c) == LAMBDA_EXPRESSION)
        .and_then(|c| tree.last_child(c))
        .is_none_or(|c| tree.kind(c) != FUNCTION_LITERAL)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/UnnecessaryParenthesesBeforeTrailingLambdaRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    //!
    //! Plus the wrapper spec UnnecessaryParenthesesBeforeTrailingLambdaSpec.kt from
    //! detekt-rules-ktlint-wrapper (detekt contributors; Apache License 2.0).

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "UnnecessaryParenthesesBeforeTrailingLambda";

    /// Remove unnecessary parentheses in function call followed by lambda
    #[test]
    fn remove_unnecessary_parentheses_in_function_call_followed_by_lambda() {
        let code = r#"fun countDash(input: String) =
    "some-string".count() { it == '-' }"#;
        let formatted = r#"fun countDash(input: String) =
    "some-string".count { it == '-' }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 24, "Empty parentheses in function call followed by lambda are unnecessary")]);
        t.assert_formatted(formatted);
    }

    /// Issue 2884 - Given some a call expression ending with a lambda argument, followed by an empty argument list followed by another lambda argument then do not remove empty parameter list
    #[test]
    fn issue_2884_call_expression_ending_with_lambda_followed_by_empty_argument_list() {
        let code = r#"fun fooBar(foo: () -> String): (() -> String) -> String = { bar -> foo().plus("  ").plus(bar()) }

val foobar = fooBar { "Hello" }() { "world" }"#;
        lint(ID, code).assert_no_violations();
    }

    /// Issue 3016 - Given some nested call expressions, and outmost call expression does not have arguments, and ending with a lambda argument then do not remove empty parameter list
    #[test]
    fn issue_3016_nested_call_expressions() {
        let code = r#"class Foo
class Bar
class Baz
operator fun Foo.invoke() = Bar()
operator fun Bar.invoke() = Baz()
inline operator fun Baz.invoke(function: () -> Unit) {}

fun main() {
    val foo = Foo()
    foo()()() {} // Do not remove empty parameter list
    val bar = Bar()
    bar()() {} // Do not remove empty parameter list
    val baz = Baz()
    baz() {} // Empty parameter list is to be removed
}"#;
        let formatted = r#"class Foo
class Bar
class Baz
operator fun Foo.invoke() = Bar()
operator fun Bar.invoke() = Baz()
inline operator fun Baz.invoke(function: () -> Unit) {}

fun main() {
    val foo = Foo()
    foo()()() {} // Do not remove empty parameter list
    val bar = Bar()
    bar()() {} // Do not remove empty parameter list
    val baz = Baz()
    baz {} // Empty parameter list is to be removed
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(14, 8, "Empty parentheses in function call followed by lambda are unnecessary")]);
        t.assert_formatted(formatted);
    }

    /// Wrapper spec: reports unnecessary parentheses before trailing lambda
    #[test]
    fn wrapper_reports_unnecessary_parentheses() {
        let code = "fun countDash(input: String) =\n    \"some-string\".count() { it == '-' }";
        assert_eq!(lint(ID, code).violations().len(), 1);
    }

    /// Wrapper spec: does not report unnecessary parentheses before trailing lambda
    #[test]
    fn wrapper_does_not_report() {
        let code = "fun countDash(input: String) =\n    \"some-string\".count { it == '-' }";
        lint(ID, code).assert_no_violations();
    }
}
