//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UselessPostfixExpression.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util::nodes_in;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UselessPostfixExpression",
            rule_set: "potential-bugs",
            description: "The incremented or decremented value is unused. This value is replaced with the original value.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UselessPostfixExpression { meta: meta.clone() }),
    }
}

struct UselessPostfixExpression {
    meta: RuleMeta,
}

/// `++` / `--` postfix expression.
fn is_increment_or_decrement(t: &SyntaxTree, e: NodeId) -> bool {
    t.kind(e) == POSTFIX_EXPRESSION && matches!(t.operation_token(e), Some(PLUSPLUS | MINUSMINUS))
}

/// `getChildrenOfType<KtPostfixExpression>()` filtered to `++` / `--`.
fn postfix_children(t: &SyntaxTree, e: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    t.children(e).filter(move |c| is_increment_or_decrement(t, *c))
}

fn report(ctx: &mut FileContext<'_>, postfix: NodeId) {
    let text = ctx.tree.node_text(postfix);
    let message = format!("The result of the postfix expression: {text} will not be used and is therefore useless.");
    ctx.report(postfix, message);
}

impl Rule for UselessPostfixExpression {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // detekt's visitor does not descend into return and binary expressions, and its
        // `properties` (names of the last visited class's properties) are replaced on every
        // visited class and never restored. Replay the visit in preorder.
        let mut events: Vec<NodeId> = [CLASS, ENUM_ENTRY, RETURN, BINARY_EXPRESSION].iter().flat_map(|k| ctx.nodes(*k)).copied().collect();
        events.sort_unstable();
        let mut properties: Vec<&str> = Vec::new();
        let mut skip_until = 0;
        for e in events {
            if e.0 < skip_until {
                continue;
            }
            match t.kind(e) {
                CLASS | ENUM_ENTRY => {
                    properties.clear();
                    properties.extend(t.body_declarations(e).into_iter().filter(|d| t.kind(*d) == PROPERTY).filter_map(|p| t.name(p)));
                    properties.extend(t.value_parameters(e).into_iter().filter(|p| t.has_val_or_var(*p)).filter_map(|p| t.name(p)));
                }
                RETURN => {
                    skip_until = t.node(e).subtree_end;
                    let Some(returned) = t.returned_expression(e) else { continue };
                    let should_be_reported = |postfix: NodeId| {
                        let receiver = t.unary_base(postfix).map(|b| t.node_text(b));
                        match t.parent_or_self_of_kinds(postfix, &[FUN]) {
                            Some(f) => nodes_in(ctx, PROPERTY, f).iter().any(|p| t.name(*p) == receiver),
                            None => receiver.is_none_or(|r| !properties.contains(&r)),
                        }
                    };
                    let mut found: Vec<NodeId> = Vec::new();
                    if is_increment_or_decrement(t, returned) && should_be_reported(returned) {
                        found.push(returned);
                    }
                    found.extend(postfix_children(t, returned).filter(|p| should_be_reported(*p)));
                    for p in found {
                        report(ctx, p);
                    }
                }
                _ => {
                    skip_until = t.node(e).subtree_end;
                    let left_text = t.binary_left(e).map(|l| t.node_text(l));
                    let Some(right) = t.binary_right(e) else { continue };
                    let mut found: Vec<NodeId> = Vec::new();
                    // `leftIdentifierText == postfixExpression.firstChild?.text`
                    let check = |p: NodeId| left_text.is_some() && t.first_child(p).map(|c| t.node_text(c)) == left_text;
                    if is_increment_or_decrement(t, right) && check(right) {
                        found.push(right);
                    }
                    found.extend(postfix_children(t, right).filter(|p| check(*p)));
                    for p in found {
                        report(ctx, p);
                    }
                }
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UselessPostfixExpressionSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn overrides_the_incremented_integer() {
        let code = r#"
                fun f() {
                    var i = 0
                    i = i-- // invalid
                    i = 1 + i++ // invalid
                    i = i++ + 1 // invalid
                }
        "#;
        let findings = lint(super::provider(), &trim_indent(code));
        assert_eq!(
            messages(&findings),
            [
                "The result of the postfix expression: i-- will not be used and is therefore useless.",
                "The result of the postfix expression: i++ will not be used and is therefore useless.",
                "The result of the postfix expression: i++ will not be used and is therefore useless.",
            ]
        );
    }

    #[test]
    fn does_not_override_the_incremented_integer() {
        let code = r#"
                fun f() {
                    var i = 0
                    var j = 0
                    j = i++
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn returns_no_incremented_value() {
        let code = r#"
                fun f(): Int {
                    var i = 0
                    var j = 0
                    if (i == 0) return 1 + j++
                    return i++
                }
        "#;
        assert_eq!(findings(code), 2);
    }

    #[test]
    fn return_with_dot_expression() {
        let code = r#"
                fun f(): String {
                    var id = 0
                    return id++.toString()
                }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn should_not_report_field_increments() {
        let code = r#"
                class Test {
                    private var runningId: Long = 0

                    fun increment() {
                        runningId++
                    }

                    fun getId(): Long {
                        return runningId++
                    }

                    fun getIdString(): String {
                        return runningId++.toString()
                    }

                }

                class Foo(var i: Int = 0) {
                    fun getIdAndIncrement(): Int {
                        return i++
                    }
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn should_detect_properties_shadowing_fields_that_are_incremented() {
        let code = r#"
                class Test {
                    private var runningId: Long = 0

                    fun getId(): Long {
                        var runningId: Long = 0
                        return runningId++
                    }
                }

                class Foo(var i: Int = 0) {
                    fun foo(): Int {
                        var i = 0
                        return i++
                    }
                }
        "#;
        assert_eq!(findings(code), 2);
    }

    #[test]
    fn should_not_report_double_bang_in_a_return_statement() {
        let code = r#"
                val str: String? = ""

                fun f1(): String {
                    return str!!
                }

                fun f2(): Int {
                    return str!!.count()
                }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn should_not_report_double_bang_in_a_standalone_expression() {
        let code = r#"
                fun f() {
                    val str: String? = ""
                    str!!
                }
        "#;
        assert_eq!(findings(code), 0);
    }
}
