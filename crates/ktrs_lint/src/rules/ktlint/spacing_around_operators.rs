//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundOperatorsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundOperators.kt (detekt
//! contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::NodeId;

use super::common::{emit_with_fix, upsert_whitespace_after, upsert_whitespace_before, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundOperators",
            rule_set: RULE_SET,
            description: "Reports spaces around operators",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundOperators { meta: meta.clone() }),
    }
}

struct SpacingAroundOperators {
    meta: RuleMeta,
}

/// `OPERATORS`.
const OPERATORS: [SyntaxKind; 23] = [
    ANDAND, ARROW, DIV, DIVEQ, ELVIS, EQ, EQEQ, EQEQEQ, EXCLEQ, EXCLEQEQEQ, GT, GTEQ, LT, LTEQ, MINUS, MINUSEQ, MUL, MULTEQ,
    OROR, PERC, PERCEQ, PLUS, PLUSEQ,
];

fn visit(ctx: &mut FileContext<'_>, node: NodeId) {
    let tree = ctx.tree;
    let kind = tree.kind(node);
    let parent_kind = tree.parent(node).map(|p| tree.kind(p));
    // `isUnaryOperator()`: `parent { OPERATION_REFERENCE }?.parent` is a PREFIX_EXPRESSION. An
    // OPERATION_REFERENCE only wraps the operator token, so the closest one is the direct parent.
    if parent_kind == Some(OPERATION_REFERENCE)
        && tree.parent(node).and_then(|p| tree.parent(p)).is_some_and(|gp| tree.kind(gp) == PREFIX_EXPRESSION)
    {
        // Allow `val foo = -1`
        return;
    }
    // `isSpreadOperator()`: allow `foo(*array)`
    if kind == MUL && parent_kind == Some(VALUE_ARGUMENT) {
        return;
    }
    if matches!(kind, LT | GT | MUL) && parent_kind != Some(OPERATION_REFERENCE) {
        // Allow `<T> fun foo(...)`, `class Foo<T> { ... }` and `Foo<*>`
        return;
    }
    // `isImport()`: allow `import *`
    if tree.is_part_of(node, IMPORT_DIRECTIVE) {
        return;
    }
    let spacing_before = tree.kt_prev_leaf(node).is_some_and(|p| tree.is_white_space(p));
    let spacing_after = tree.kt_next_leaf(node).is_some_and(|n| tree.is_white_space(n));
    let text = tree.node_text(node);
    match (spacing_before, spacing_after) {
        (false, false) => emit_with_fix(ctx, node, tree.start(node), format!("Missing spacing around \"{text}\""), || {
            vec![upsert_whitespace_before(tree, node, " "), upsert_whitespace_after(tree, node, " ")]
        }),
        (false, true) => emit_with_fix(ctx, node, tree.start(node), format!("Missing spacing before \"{text}\""), || {
            vec![upsert_whitespace_before(tree, node, " ")]
        }),
        (true, false) => emit_with_fix(ctx, node, tree.end(node), format!("Missing spacing after \"{text}\""), || {
            vec![upsert_whitespace_after(tree, node, " ")]
        }),
        (true, true) => {}
    }
}

impl Rule for SpacingAroundOperators {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        for kind in OPERATORS {
            for &node in ctx.nodes(kind) {
                visit(ctx, node);
            }
        }
        // `node.elementType == IDENTIFIER && node.parent?.elementType == OPERATION_REFERENCE`
        // (infix function calls such as `a shl b`).
        for &op in ctx.nodes(OPERATION_REFERENCE) {
            let tree = ctx.tree;
            for c in tree.children(op) {
                if tree.kind(c) == IDENTIFIER {
                    visit(ctx, c);
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundOperatorsRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundOperators";

    /// Given a simple operator
    #[test]
    fn given_a_simple_operator() {
        for operator in ["+", "-", "/", "*", "<", "<=", ">", ">=", "==", "===", "!=", "!=="] {
            let code = format!(
                "val foo1 = 1{operator}2\nval foo2 = 1{operator} 2\nval foo3 = 1 {operator}2\nval foo4 = 1 {operator} 2"
            );
            let formattedcode = format!(
                "val foo1 = 1 {operator} 2\nval foo2 = 1 {operator} 2\nval foo3 = 1 {operator} 2\nval foo4 = 1 {operator} 2"
            );
            let around = format!("Missing spacing around \"{operator}\"");
            let before = format!("Missing spacing before \"{operator}\"");
            let after = format!("Missing spacing after \"{operator}\"");
            let t = lint(ID, &code);
            t.assert_violations(&[(1, 13, &around), (2, 13, &before), (3, 14 + operator.len() as u32, &after)]);
            t.assert_formatted(&formattedcode);
        }
    }


    /// Given a unary prefix operator
    #[test]
    fn given_a_unary_prefix_operator() {
        {
        // operator = '+'
            let code = r#"val foo = +1"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
        // operator = '++'
            let code = r#"val foo = ++1"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
        // operator = '-'
            let code = r#"val foo = -1"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
        // operator = '--'
            let code = r#"val foo = --1"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
        // operator = '!'
            let code = r#"val foo = !1"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given a unary postfix operator
    #[test]
    fn given_a_unary_postfix_operator() {
        {
        // operator = '++'
            let code = r#"val foo = 1++"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
        // operator = '--'
            let code = r#"val foo = 1--"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given a unary operator
    #[test]
    fn given_a_unary_operator() {
        let code = r#"val foo1 = +1
val foo2 = -1"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given the in operator
    #[test]
    fn given_the_in_operator() {
        let code = r#"var x = 1 in 3..4"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a function with default parameter value
    #[test]
    fn given_a_function_with_default_parameter_value() {
        let code = r#"fun foo1(a=true)
fun foo2(a= true)
fun foo3(a =true)
fun foo4(a = true)"#;
        let formattedcode = r#"fun foo1(a = true)
fun foo2(a = true)
fun foo3(a = true)
fun foo4(a = true)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 11, "Missing spacing around \"=\""),
            (2, 11, "Missing spacing before \"=\""),
            (3, 13, "Missing spacing after \"=\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given some generic type then do not handle angle brackets as comparator operator
    #[test]
    fn given_some_generic_type_then_do_not_handle_angle_brackets_as_comparator_operator() {
        let code = r#"val foo = fn(arrayOfNulls<Any>(0))"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given some assignment operators missing spaces around the operator
    #[test]
    fn given_some_assignment_operators_missing_spaces_around_the_operator() {
        let code = r#"val foo1="foo"
val foo2= "foo"
val foo3 ="foo"
val foo4 = "foo""#;
        let formattedcode = r#"val foo1 = "foo"
val foo2 = "foo"
val foo3 = "foo"
val foo4 = "foo""#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 9, "Missing spacing around \"=\""),
            (2, 9, "Missing spacing before \"=\""),
            (3, 11, "Missing spacing after \"=\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an augmented assignment operator > Given some augmented assignment operators missing spaces around the operator
    #[test]
    fn given_an_augmented_assignment_operator_given_some_augmented_assignment_operators_missing_s() {
        let code = r#"fun main() {
    var i = 1
    i+=1
    i-=1
    i/=1
    i*=1
}"#;
        let formattedcode = r#"fun main() {
    var i = 1
    i += 1
    i -= 1
    i /= 1
    i *= 1
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 6, "Missing spacing around \"+=\""),
            (4, 6, "Missing spacing around \"-=\""),
            (5, 6, "Missing spacing around \"/=\""),
            (6, 6, "Missing spacing around \"*=\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an augmented assignment operator > Given some augmented assignment operators missing spaces before the operator
    #[test]
    fn given_an_augmented_assignment_operator_given_some_augmented_assignment_operators_missing_s_2() {
        let code = r#"fun main() {
    var i = 1
    i+= 1
    i-= 1
    i/= 1
    i*= 1
}"#;
        let formattedcode = r#"fun main() {
    var i = 1
    i += 1
    i -= 1
    i /= 1
    i *= 1
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 6, "Missing spacing before \"+=\""),
            (4, 6, "Missing spacing before \"-=\""),
            (5, 6, "Missing spacing before \"/=\""),
            (6, 6, "Missing spacing before \"*=\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given an augmented assignment operator > Given some augmented assignment operators missing spaces after the operator
    #[test]
    fn given_an_augmented_assignment_operator_given_some_augmented_assignment_operators_missing_s_3() {
        let code = r#"fun main() {
    var i = 1
    i +=1
    i -=1
    i /=1
    i *=1
}"#;
        let formattedcode = r#"fun main() {
    var i = 1
    i += 1
    i -= 1
    i /= 1
    i *= 1
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing spacing after \"+=\""),
            (4, 9, "Missing spacing after \"-=\""),
            (5, 9, "Missing spacing after \"/=\""),
            (6, 9, "Missing spacing after \"*=\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a wildcard import then do no require spacing around the wildcard
    #[test]
    fn given_a_wildcard_import_then_do_no_require_spacing_around_the_wildcard() {
        let code = r#"import a.b.*"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a spread operator as function parameter value then do no require spacing around the spread operator
    #[test]
    fn given_a_spread_operator_as_function_parameter_value_then_do_no_require_spacing_around_the() {
        let code = r#"fun main() {
    call(*v)
    call(1, *v, 2)
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a type argument list, containing a wildcard type then do not require space around the wildcard
    #[test]
    fn given_a_type_argument_list_containing_a_wildcard_type_then_do_not_require_space_around_the() {
        let code = r#"val foo = Map<PropertyType<*>>"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a custom DSL
    #[test]
    fn given_a_custom_dsl() {
        let code = r#"fun foo() {
    every { foo() }returns(bar)andThen(baz)
    every { foo() }returns (bar)andThen (baz)
    every { foo() } returns(bar) andThen(baz)
}"#;
        let formattedcode = r#"fun foo() {
    every { foo() } returns (bar) andThen (baz)
    every { foo() } returns (bar) andThen (baz)
    every { foo() } returns (bar) andThen (baz)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 20, "Missing spacing around \"returns\""),
            (2, 32, "Missing spacing around \"andThen\""),
            (3, 20, "Missing spacing before \"returns\""),
            (3, 33, "Missing spacing before \"andThen\""),
            (4, 28, "Missing spacing after \"returns\""),
            (4, 41, "Missing spacing after \"andThen\""),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a binary operator inside a unary expression
    #[test]
    fn given_a_binary_operator_inside_a_unary_expression() {
        let code = r#"val foo1 = !(null?:true)
val foo2 = !(null?: true)
val foo3 = !(null ?:true)
val foo4 = !(null ?: true)"#;
        let formattedcode = r#"val foo1 = !(null ?: true)
val foo2 = !(null ?: true)
val foo3 = !(null ?: true)
val foo4 = !(null ?: true)"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (1, 18, "Missing spacing around \"?:\""),
            (2, 18, "Missing spacing before \"?:\""),
            (3, 21, "Missing spacing after \"?:\""),
        ]);
        t.assert_formatted(formattedcode);
    }
}
