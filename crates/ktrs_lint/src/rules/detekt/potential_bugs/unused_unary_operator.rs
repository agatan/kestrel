//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/UnusedUnaryOperator.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UnusedUnaryOperator, "UnusedUnaryOperator", "potential-bugs", "This unary operator is unused.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &e in ctx.nodes(PREFIX_EXPRESSION) {
        if t.unary_base(e).is_none() || !matches!(t.operation_token(e), Some(PLUS | MINUS)) {
            continue;
        }
        // The operator starts a line: the whitespace/comments before it contain a line break.
        let mut starts_line = false;
        let mut i = e.0;
        while i > 0 {
            i -= 1;
            let n = ktrs_syntax::NodeId(i);
            let k = t.kind(n);
            if !k.is_token() {
                continue;
            }
            match k {
                WHITE_SPACE => {
                    if t.node_text(n).contains('\n') {
                        starts_line = true;
                        break;
                    }
                }
                EOL_COMMENT | BLOCK_COMMENT | DOC_COMMENT | SHEBANG_COMMENT => {}
                _ => break,
            }
        }
        if !starts_line {
            continue;
        }
        // `parentBinaryExpressionOrThis()`.
        let mut parent_or_self = e;
        while let Some(p) = t.parent(parent_or_self).filter(|p| t.kind(*p) == BINARY_EXPRESSION) {
            parent_or_self = p;
        }
        if is_used_as_expression(t, sem, parent_or_self) {
            continue;
        }
        if t.operation_reference(e).is_some_and(|op| sem.reference(op).is_some() || sem.call(op).is_some()) {
            continue;
        }
        let text = t.node_text(parent_or_self);
        ctx.report(e, format!("This '{text}' is not used"));
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/UnusedUnaryOperatorSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(unused_plus_operator, "", r#"fun test() {
    val x = 1 + 2
        + 3
}"#, ["This '+ 3' is not used"]);
    typed_messages!(unused_minus_operator, "", r#"fun test() {
    val x = 1 + 2
        - 3
}"#, ["This '- 3' is not used"]);
    typed_messages!(unused_plus_operator_in_binary_expression, "", r#"fun test() {
    val x = 1 + 2
        + 3 + 4 + 5
}"#, ["This '+ 3 + 4 + 5' is not used"]);
    typed_case!(used_plus_operator, "", r#"fun test() {
    val x = (1 + 2
        + 3 + 4 + 5)
}"#, 0);
    typed_case!(used_minus_operator, "", r#"fun test() {
    val x = -1
}"#, 0);
    typed_case!(used_as_return_value, "", r#"fun test(): Int {
    return -1
}"#, 0);
    typed_case!(used_as_value_argument, "", r#"fun foo(x: Int) {}
fun test() {
    foo(x = -1)
}"#, 0);
    typed_case!(used_as_annotation_value_argument, "", r#"annotation class Ann(val x: Int)
@Ann(x = -1)
val y = 2"#, 0);
    typed_case!(overloaded_unary_operator, "", r#"data class Foo(val x: Int)
operator fun Foo.plus(other: Foo) = Foo(this.x + other.x)
operator fun Foo.unaryMinus() = Foo(-x)
fun test() {
    val p = Foo(1) + Foo(2)
        - Foo(3)
}"#, 0);
    typed_case!(var_assignment_by_if_expression, "", r#"fun test(b: Boolean) {
    var x = 0
    x = if (b) {
        -1
    } else {
        1
    }
}"#, 0);

}
