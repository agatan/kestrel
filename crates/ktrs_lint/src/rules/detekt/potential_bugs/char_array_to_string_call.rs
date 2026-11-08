//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/CharArrayToStringCall.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(CharArrayToStringCall, "CharArrayToStringCall", "potential-bugs", "`CharArray.toString()` call does not return expected result.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    let class_of = |e| sem.expression_type(e).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name());
    let mut found = Vec::new();
    for &q in ctx.nodes(DOT_QUALIFIED_EXPRESSION).iter().chain(ctx.nodes(SAFE_ACCESS_EXPRESSION)) {
        let Some(selector) = t.selector_expression(q).filter(|s| t.kind(*s) == CALL_EXPRESSION) else { continue };
        let receiver = t.receiver_expression(q);
        if receiver.and_then(class_of).as_deref() == Some("kotlin.CharArray") && sem.call(selector).is_some_and(|c| c.kind() == ktrs_semantic::CallKind::Function && c.fq_name() == "kotlin.Any.toString") {
            found.push(q);
        }
    }
    for &b in ctx.nodes(BINARY_EXPRESSION) {
        let Some(right) = t.binary_right(b) else { continue };
        if class_of(right).as_deref() == Some("kotlin.CharArray") && class_of(b).as_deref() == Some("kotlin.String") {
            found.push(right);
        }
    }
    for &entry in ctx.nodes(SHORT_STRING_TEMPLATE_ENTRY).iter().chain(ctx.nodes(LONG_STRING_TEMPLATE_ENTRY)) {
        let Some(e) = t.children(entry).find(|c| crate::psi::is_expression(t.kind(*c))) else { continue };
        if class_of(e).as_deref() == Some("kotlin.CharArray") {
            found.push(e);
        }
    }
    found.sort();
    for n in found {
        ctx.report(n, "Use `concatToString()` call instead of `toString()` call.");
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/CharArrayToStringCallSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(tostring_calls, "", r#"fun main() {
    val s = ""
    val charArray = "hello".toCharArray()

    println("$s$charArray")
    println(charArray.toString())
    println(s + charArray)

    println("$s${"hello".toCharArray()}")
    println("hello".toCharArray().toString())
    println(s + "hello".toCharArray())
}"#, 6);
    typed_case!(not_tostring_calls, "", r#"fun main() {
    val charArray = "hello".toCharArray()
    println(charArray)
}"#, 0);
    typed_case!(concattostring_calls, "", r#"fun main() {
    val s = ""
    val charArray = "hello".toCharArray()

    println("$s${charArray.concatToString()}")
    println(charArray.concatToString())
    println(s + charArray.concatToString())
}"#, 0);

}
