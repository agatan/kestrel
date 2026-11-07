//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundUnaryOperatorRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundUnaryOperator.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, remove, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundUnaryOperator",
            rule_set: RULE_SET,
            description: "Reports spaces around unary operator",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundUnaryOperator { meta: meta.clone() }),
    }
}

struct SpacingAroundUnaryOperator {
    meta: RuleMeta,
}

impl SpacingAroundUnaryOperator {
    fn visit(ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = ctx.tree;
        // ignore: var a = + /* comment */ 1
        // (a direct child is part of a comment only if it is a comment token itself)
        if tree.children(node).any(|c| tree.is_part_of_comment(c)) {
            return;
        }
        if let Some(ws) = tree.children(node).find(|c| tree.is_white_space(*c)) {
            let message = format!("Unexpected spacing in {}", tree.node_text(node).replace('\n', "\\n"));
            emit_with_fix(ctx, node, tree.start(ws), message, || vec![remove(tree, ws)]);
        }
    }
}

impl Rule for SpacingAroundUnaryOperator {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for &node in ctx.nodes(PREFIX_EXPRESSION) {
            Self::visit(ctx, node);
        }
        for &node in ctx.nodes(POSTFIX_EXPRESSION) {
            Self::visit(ctx, node);
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundUnaryOperatorRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundUnaryOperator";

    /// Given the '++' operator
    #[test]
    fn given_the_operator() {
        let code = r#"fun foo1(i: Int) = i++
fun foo2(i: Int) = i ++
fun foo3(i: Int) = ++i
fun foo4(i: Int) = ++ i
fun foo5(i: Int) = ++
    i"#;
        let formattedcode = r#"fun foo1(i: Int) = i++
fun foo2(i: Int) = i++
fun foo3(i: Int) = ++i
fun foo4(i: Int) = ++i
fun foo5(i: Int) = ++i"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 21, "Unexpected spacing in i ++"),
            (4, 22, "Unexpected spacing in ++ i"),
            (5, 22, "Unexpected spacing in ++\\n    i"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given the '--' operator
    #[test]
    fn given_the_operator_2() {
        let code = r#"fun foo1(i: Int) = i--
fun foo2(i: Int) = i --
fun foo3(i: Int) = --i
fun foo4(i: Int) = -- i
fun foo5(i: Int) = --
    i"#;
        let formattedcode = r#"fun foo1(i: Int) = i--
fun foo2(i: Int) = i--
fun foo3(i: Int) = --i
fun foo4(i: Int) = --i
fun foo5(i: Int) = --i"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 21, "Unexpected spacing in i --"),
            (4, 22, "Unexpected spacing in -- i"),
            (5, 22, "Unexpected spacing in --\\n    i"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given the '-' operator
    #[test]
    fn given_the_operator_3() {
        let code = r#"val foo1 = -1
val foo2 = - 1
val foo3 = -
    1
val foo4 = -1 in -100..-1
val foo5 = - 1 in -100..-1
val foo6 = -1 in - 100..-1
val foo7 = -1 in -100..- 1
val foo8 = -
    1 in -100..-1
val foo9 = -1 in -
    100..-1
val foo10 = -1 in -100..-
    1"#;
        let formattedcode = r#"val foo1 = -1
val foo2 = -1
val foo3 = -1
val foo4 = -1 in -100..-1
val foo5 = -1 in -100..-1
val foo6 = -1 in -100..-1
val foo7 = -1 in -100..-1
val foo8 = -1 in -100..-1
val foo9 = -1 in -100..-1
val foo10 = -1 in -100..-1"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 13, "Unexpected spacing in - 1"),
            (3, 13, "Unexpected spacing in -\\n    1"),
            (6, 13, "Unexpected spacing in - 1"),
            (7, 19, "Unexpected spacing in - 100"),
            (8, 25, "Unexpected spacing in - 1"),
            (9, 13, "Unexpected spacing in -\\n    1"),
            (11, 19, "Unexpected spacing in -\\n    100"),
            (13, 26, "Unexpected spacing in -\\n    1"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given the '!' operator
    #[test]
    fn given_the_operator_4() {
        let code = r#"fun foo1(i: Int) = !i
fun foo2(i: Int) = ! i
fun foo3(i: Int) = !
    i"#;
        let formattedcode = r#"fun foo1(i: Int) = !i
fun foo2(i: Int) = !i
fun foo3(i: Int) = !i"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 21, "Unexpected spacing in ! i"),
            (3, 21, "Unexpected spacing in !\\n    i"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given the '!!' operator
    #[test]
    fn given_the_operator_5() {
        let code = r#"val foo1 = "foo"!!.length
val foo2 = "foo" !!.length
val foo3 = "foo"!! .length
val foo4 = "foo"!!
    .length"#;
        let formattedcode = r#"val foo1 = "foo"!!.length
val foo2 = "foo"!!.length
val foo3 = "foo"!! .length
val foo4 = "foo"!!
    .length"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 17, "Unexpected spacing in \"foo\" !!"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some calculation using multiple unary operators
    #[test]
    fn given_some_calculation_using_multiple_unary_operators() {
        let code = r#"fun foo1(i: Int) = - (-- i) + 1 + 1
fun foo2(i: Int) = - (++ i) + 1 + 1
fun foo3(i: Int) = + 1 - 1 + (- 1)
fun foo4(): Int {
    var f = 0
    if (- 1 < - f && + f > - 10) {
        f += -1 + 2 + - 3 - 4 + (- 4)
    }
    return f
}"#;
        let formattedcode = r#"fun foo1(i: Int) = -(--i) + 1 + 1
fun foo2(i: Int) = -(++i) + 1 + 1
fun foo3(i: Int) = +1 - 1 + (-1)
fun foo4(): Int {
    var f = 0
    if (-1 < -f && +f > -10) {
        f += -1 + 2 + -3 - 4 + (-4)
    }
    return f
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 21, "Unexpected spacing in - (-- i)"),
            (1, 25, "Unexpected spacing in -- i"),
            (2, 21, "Unexpected spacing in - (++ i)"),
            (2, 25, "Unexpected spacing in ++ i"),
            (3, 21, "Unexpected spacing in + 1"),
            (3, 32, "Unexpected spacing in - 1"),
            (6, 10, "Unexpected spacing in - 1"),
            (6, 16, "Unexpected spacing in - f"),
            (6, 23, "Unexpected spacing in + f"),
            (6, 29, "Unexpected spacing in - 10"),
            (7, 24, "Unexpected spacing in - 3"),
            (7, 35, "Unexpected spacing in - 4"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some comment before or after the unary '-' operator
    #[test]
    fn given_some_comment_before_or_after_the_unary_operator() {
        let code = r#"val foo1 = - /* comment */ (1 + 1)
val foo2 = /* comment */- 1
val foo3 = - 1/* comment */ + 1"#;
        let formattedcode = r#"val foo1 = - /* comment */ (1 + 1)
val foo2 = /* comment */-1
val foo3 = -1/* comment */ + 1"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 26, "Unexpected spacing in - 1"),
            (3, 13, "Unexpected spacing in - 1"),
        ]);
        t.assert_formatted(formattedcode);
    }
}
