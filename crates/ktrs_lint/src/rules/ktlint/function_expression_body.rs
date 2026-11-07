//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionExpressionBodyRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper FunctionExpressionBody.kt (detekt contributors;
//! Apache License 2.0). The wrapper's `indentSize`/`maxLineLength` settings do not influence linting:
//! the rule only stops when the indent config is disabled, which an integer `indentSize` never causes.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit_with_fix, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionExpressionBody",
            rule_set: RULE_SET,
            description: "Function body containing only a return or throw expression should be an expression body.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionExpressionBody { meta: meta.clone() }),
    }
}

struct FunctionExpressionBody {
    meta: RuleMeta,
}

const MESSAGE: &str = "Function body should be replaced with body expression";

impl Rule for FunctionExpressionBody {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &block in ctx.nodes(BLOCK) {
            let Some(fun) = tree.parent(block).filter(|p| tree.kind(*p) == FUN) else { continue };
            let only = containing_only(tree, block);
            if let Some(ret) = only.filter(|n| tree.kind(*n) == RETURN && count_return_keywords(tree, block) <= 1) {
                let code_sibling = tree
                    .find_child(ret, RETURN_KEYWORD)
                    .and_then(|kw| tree.next_sibling_matching(kw, |s| !tree.is_white_space(s)));
                if let Some(code_sibling) = code_sibling {
                    // Fix: the block is replaced by `= <code sibling>` (the whitespace before the block is kept).
                    emit_with_fix(ctx, block, tree.start(block), MESSAGE, || {
                        vec![Edit {
                            start: tree.start(block),
                            end: tree.end(block),
                            replacement: format!("= {}", tree.node_text(code_sibling)),
                        }]
                    });
                }
            }
            if let Some(throw) = only.filter(|n| tree.kind(*n) == THROW) {
                emit_with_fix(ctx, block, tree.start(block), MESSAGE, || vec![throw_fix(tree, fun, block, throw)]);
            }
        }
    }
}

/// `containingOnly`: the single child that is not a brace or whitespace (comments count).
fn containing_only(tree: &SyntaxTree, block: NodeId) -> Option<NodeId> {
    let mut it = tree.children(block).filter(|c| !matches!(tree.kind(*c), LBRACE | RBRACE | WHITE_SPACE));
    let first = it.next()?;
    it.next().is_none().then_some(first)
}

/// `countReturnKeywords`: number of `return` keywords inside the block.
fn count_return_keywords(tree: &SyntaxTree, block: NodeId) -> usize {
    tree.descendants(block).filter(|d| tree.kind(*d) == RETURN_KEYWORD).count()
}

/// Fix for a body with only a `throw`: remove the whitespace before the block, add `: Unit` when the function has
/// no type reference, and replace the block by `= <throw expression>`.
fn throw_fix(tree: &SyntaxTree, fun: NodeId, block: NodeId, throw: NodeId) -> Edit {
    let mut start = tree.start(block);
    let mut prev: Option<NodeId> = None;
    for c in tree.children(fun) {
        if c == block {
            break;
        }
        prev = Some(c);
    }
    if let Some(ws) = prev.filter(|p| tree.is_white_space(*p)) {
        start = tree.start(ws);
    }
    let has_type_reference = tree.find_child(fun, TYPE_REFERENCE).is_some();
    let unit: &str = if has_type_reference { "" } else { ": Unit" };
    Edit { start, end: tree.end(block), replacement: format!("{unit} = {}", tree.node_text(throw)) }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FunctionExpressionBodyRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "FunctionExpressionBody";

    /// Given a function body without any statement
    #[test]
    fn given_a_function_body_without_any_statement() {
        let code = r#"fun foo() {
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function body with a comment but without any statement
    #[test]
    fn given_a_function_body_with_a_comment_but_without_any_statement() {
        let code = r#"fun foo() {
    // some comment
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function body with a return statement
    #[test]
    fn given_a_function_body_with_a_return_statement() {
        let code = r#"fun foo() {
    return "foo"
}"#;
        let formattedcode = r#"fun foo() = "foo""#;
        let t = lint(ID, code);
        t.assert_formatted(formattedcode);
        t.assert_violations(&[(1, 11, "Function body should be replaced with body expression")]);
    }

    /// Given a function with a return type and a body with a return statement
    #[test]
    fn given_a_function_with_a_return_type_and_a_body_with_a_return_statement() {
        let code = r#"fun foo(): String {
    return "foo"
}"#;
        let formattedcode = r#"fun foo(): String = "foo""#;
        let t = lint(ID, code);
        t.assert_formatted(formattedcode);
        t.assert_violations(&[(1, 19, "Function body should be replaced with body expression")]);
    }

    /// Given a function body with a multiline expression as return statement
    #[test]
    fn given_a_function_body_with_a_multiline_expression_as_return_statement() {
        let code = r#"fun foo(bar: Boolean) {
    return if (bar) {
        "bar"
    } else {
        "foo"
    }
}"#;
        let formattedcode = r#"fun foo(bar: Boolean) = if (bar) {
        "bar"
    } else {
        "foo"
    }"#;
        let t = lint(ID, code);
        t.assert_formatted(formattedcode);
        t.assert_violations(&[(1, 23, "Function body should be replaced with body expression")]);
    }

    /// Given a function body with a return statement and a comment or other code leaf (parameterized)
    #[test]
    fn given_a_function_body_with_a_return_statement_and_a_comment_or_other_code_leaf() {
        for code in [
            "fun foo() {\n    // some comment\n    return \"foo\"\n}",
            "fun foo() {\n    return \"foo\" // some comment\n}",
            "fun foo() {\n    return \"foo\"\n    // some comment\n}",
            "fun foo() {\n    val bar = bar()\n    return \"foo\"\n}",
        ] {
            lint(ID, code).assert_no_violations();
        }
    }

    /// Given a function body with throws expression as only statement then convert to body expression and add Unit return type
    #[test]
    fn given_a_function_body_with_throws_expression_as_only_statement_then_convert_to_body_expres() {
        let code = r#"fun foo() {
    throw IllegalArgumentException("some message")
}"#;
        let formattedcode = r#"fun foo(): Unit = throw IllegalArgumentException("some message")"#;
        let t = lint(ID, code);
        t.assert_formatted(formattedcode);
        t.assert_violations(&[(1, 11, "Function body should be replaced with body expression")]);
    }

    /// Given a function with return type and body with throws expression as only statement then convert to body expression and keep original return type
    #[test]
    fn given_a_function_with_return_type_and_body_with_throws_expression_as_only_statement_then_c() {
        let code = r#"fun foo(): Foo {
    throw IllegalArgumentException("some message")
}"#;
        let formattedcode = r#"fun foo(): Foo = throw IllegalArgumentException("some message")"#;
        let t = lint(ID, code);
        t.assert_formatted(formattedcode);
        t.assert_violations(&[(1, 16, "Function body should be replaced with body expression")]);
    }

    /// Given a function with a single expression but having multiple return expression inside then do not convert as it results in a compilation error
    #[test]
    fn given_a_function_with_a_single_expression_but_having_multiple_return_expression_inside_the() {
        let code = r#"fun foo(): Any {
    return if (true) {
        Foo()
    } else {
        return Bar()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2394 - Given multiple function bodies with a single return statement
    #[test]
    fn issue_2394_given_multiple_function_bodies_with_a_single_return_statement() {
        let code = r#"fun foo1(): String {
    return "foo1"
}
fun foo2(): String {
    return "foo2"
}"#;
        let formattedcode = r#"fun foo1(): String = "foo1"
fun foo2(): String = "foo2""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 20, "Function body should be replaced with body expression"),
            (4, 20, "Function body should be replaced with body expression"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
