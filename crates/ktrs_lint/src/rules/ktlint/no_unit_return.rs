//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoUnitReturnRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper NoUnitReturn.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoUnitReturn",
            rule_set: RULE_SET,
            description: "Detects optional 'Unit' return types",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoUnitReturn { meta: meta.clone() }),
    }
}

struct NoUnitReturn {
    meta: RuleMeta,
}

impl Rule for NoUnitReturn {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(TYPE_REFERENCE) {
            let Some(fun) = tree.parent(node).filter(|p| tree.kind(*p) == FUN) else { continue };
            if tree.node_text(node) != "Unit" {
                continue;
            }
            let body_is_block = tree
                .next_code_sibling(node)
                .and_then(|s| tree.first_child(s))
                .is_some_and(|c| tree.kind(c) == LBRACE);
            if !body_is_block {
                continue;
            }
            emit_with_fix(ctx, node, tree.start(node), "Unnecessary \"Unit\" return type", || {
                let mut edits = Vec::new();
                // ktlint first removes the colon (`node.nextLeaf` of the composite type reference is
                // its own first leaf, so no whitespace is removed after it), then the whitespace
                // before the type reference unless it is directly preceded by a colon. As the colon
                // has already been removed at that point, that whitespace is always removed.
                if let Some(colon) = tree.find_child(fun, COLON) {
                    edits.push(remove(tree, colon));
                }
                let colon_removed = !edits.is_empty();
                let start = match tree.kt_prev_leaf(node) {
                    Some(p) if tree.is_white_space(p)
                        && (colon_removed || tree.kt_prev_leaf(p).is_none_or(|pp| tree.kind(pp) != COLON)) =>
                    {
                        tree.start(p)
                    }
                    _ => tree.start(node),
                };
                edits.push(Edit { start, end: tree.end(node), replacement: String::new() });
                edits
            });
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoUnitReturnRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "NoUnitReturn";

    /// Given a function that does not have a return type then do no return a lint error
    #[test]
    fn given_a_function_that_does_not_have_a_return_type_then_do_no_return_a_lint_error() {
        let code = r#"fun foo() {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function that does have a return type other than Unit then do no return a lint error
    #[test]
    fn given_a_function_that_does_have_a_return_type_other_than_unit_then_do_no_return_a_lint_err() {
        let code = r#"fun foo(): String = "foo""#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function that does have Unit as return type then do return a lint error
    #[test]
    fn given_a_function_that_does_have_unit_as_return_type_then_do_return_a_lint_error() {
        let code = r#"fun foo(): Unit {}
fun foo(): Unit /* test */ {}
fun foo(): /* test */ Unit {}"#;
        let formattedcode = r#"fun foo() {}
fun foo() /* test */ {}
fun foo() /* test */ {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 12, "Unnecessary \"Unit\" return type"),
            (2, 12, "Unnecessary \"Unit\" return type"),
            (3, 23, "Unnecessary \"Unit\" return type"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function that does have Unit as return type and is followed by a comment before the body then do return a lint error
    #[test]
    #[ignore = "Disabled upstream: To be fixed"]
    fn given_a_function_that_does_have_unit_as_return_type_and_is_followed_by_a_comment_before_th() {
        let code = r#"fun foo1(): Unit = bar()
fun foo2(): Unit // Some comment
    = bar()
fun foo3(): Unit /* Some comment */
    = bar()
fun foo4(): Unit
    /* Some comment */
    = bar()
fun bar() {}"#;
        let formattedcode = r#"fun foo1() = bar()
fun foo2() // Some comment
    = bar()
fun foo3() /* Some comment */
    = bar()
fun foo4()
    /* Some comment */
    = bar()
fun bar() {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 13, "Unnecessary \"Unit\" return type"),
            (2, 13, "Unnecessary \"Unit\" return type"),
            (3, 13, "Unnecessary \"Unit\" return type"),
            (5, 13, "Unnecessary \"Unit\" return type"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a function having a parameter of type Unit then do not return a lint error
    #[test]
    fn given_a_function_having_a_parameter_of_type_unit_then_do_not_return_a_lint_error() {
        let code = r#"fun foo(bar: Unit) {}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

}
