//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/NullableToStringCall.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_syntax::NodeId;

crate::simple_typed_rule!(NullableToStringCall, "NullableToStringCall", "potential-bugs", "`toString()` on nullable receiver may return the string \"null\"", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    let mut found: Vec<NodeId> = Vec::new();
    for &e in ctx.nodes(REFERENCE_EXPRESSION) {
        let call = t.parent(e).filter(|p| t.kind(*p) == CALL_EXPRESSION);
        let base = call.unwrap_or(e);
        // `getQualifiedExpressionForSelector()`.
        let qualified = t.parent(base).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.selector_expression(*p) == Some(base));
        let entry = t.parent(qualified.unwrap_or(base)).filter(|p| matches!(t.kind(*p), SHORT_STRING_TEMPLATE_ENTRY | LONG_STRING_TEMPLATE_ENTRY));
        if call.is_some_and(|c| is_calling(sem, c, &["kotlin.toString"])) {
            found.push(qualified.unwrap_or(base));
        } else if let Some(entry) = entry {
            let expression = t.children(entry).find(|c| crate::psi::is_expression(t.kind(*c)));
            if expression.is_some_and(|x| is_nullable_expression(t, sem, x, false)) {
                found.push(entry);
            }
        }
    }
    for n in found {
        let text = t.node_text(n);
        ctx.report(n, format!("This call '{text}' may return the string \"null\"."));
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/NullableToStringCallSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(reports_when_a_nullable_tostring_is_explicitly_called, "", r#"fun test(a: Any?) {
    println(a.toString())
}"#, ["This call 'a.toString()' may return the string \"null\"."]);
    typed_messages!(reports_when_a_nullable_tostring_is_implicitly_called_in_a_string_template, "", r#"fun test(a: Any?) {
    println("$a")
}"#, ["This call '$a' may return the string \"null\"."]);
    typed_messages!(reports_when_a_nullable_tostring_is_implicitly_called_in_curly_braces_in_a_string_template, "", r#"fun test(a: Any?) {
    println("${a}")
}"#, ["This call '${a}' may return the string \"null\"."]);
    typed_messages!(reports_when_a_nullable_tostring_is_implicitly_called_in_a_raw_string_template, "", r#"fun test(a: Any?) {
    println("""$a""")
}"#, ["This call '$a' may return the string \"null\"."]);
    typed_messages!(reports_when_a_nullable_tostring_is_explicitly_called_and_the_expression_is_qualified_or_call_expression, "", r#"data class Foo(val a: Any?) {
    fun bar(): Int? = null
}
fun baz(): Long? = null

fun test(foo: Foo) {
    val x = foo.a.toString()
    val y = foo.bar().toString()
    val z = baz().toString()
}"#, ["This call 'foo.a.toString()' may return the string \"null\".", "This call 'foo.bar().toString()' may return the string \"null\".", "This call 'baz().toString()' may return the string \"null\"."]);
    typed_messages!(reports_when_a_nullable_tostring_is_implicitly_called_and_the_expression_is_qualified_or_call_expression, "", r#"data class Foo(val a: Any?) {
    fun bar(): Int? = null
}
fun baz(): Long? = null

fun test(foo: Foo) {
    val x = "${foo.a}"
    val y = "${foo.bar()}"
    val z = "${baz()}"
}"#, ["This call '${foo.a}' may return the string \"null\".", "This call '${foo.bar()}' may return the string \"null\".", "This call '${baz()}' may return the string \"null\"."]);
    typed_messages!(reports_when_a_nullable_tostring_is_implicitly_called_and_the_expression_is_safe_qualified_expression, "", r#"data class Foo(val a: Any)

fun test(foo: Foo?) {
    val y = "${foo?.a}"
}"#, ["This call '${foo?.a}' may return the string \"null\"."]);
    typed_case!(does_not_report_when_a_nullable_tostring_is_not_called, "", r#"fun test(a: Any?) {
    println(a?.toString())
    println("${a ?: "-"}")
}
fun test2(a: Any) {
    println(a.toString())
    println("$a")
    println("${a}")
    println("""$a""")
}
fun test3(a: Any?) {
    if (a != null) {
        println(a.toString())
        println("$a")
        println("${a}")
        println("""$a""")
    }
}
fun test4(a: Any?) {
    requireNotNull(a)
    println(a.toString())
    println("$a")
    println("${a}")
    println("""$a""")
}

data class Foo(val a: Any?)
fun test5(foo: Foo) {
    if (foo.a == null) return
    val x = foo.a.toString()
    val y = "${foo.a}"
}

data class Bar(val a: Any)
fun test6(bar: Bar?) {
    if (bar == null) return
    val y = "${bar?.a}"
}"#, 0);
    typed_case!(ignores_platform_types, "", r#"class Foo(val a: Any) {
    fun test(foo: Foo?) {
        // getSimpleName() is not annotated with nullability information in the JDK, so compiler treats
        // it as a platform type with unknown nullability. IDE behavior is different as it can take
        // advantage of external annotations, which unfortunately isn't supported in the compiler, so we
        // whitelist all platform types to avoid false positives.
        val y = "${javaClass.simpleName}"
    }
}"#, 0);
    typed_case!(reports_expressions_in_lambda, "", r#"fun undetected1(): String = 1.let {
    val x: String? = null
    "hi $x"
}

fun undetected2(): String = 1.let {
    val x: Any? = null
    "hi ${x.toString()}"
}

fun undetected3(): String {
    val x: String? = null
    return 1.let {
        "hi $x"
    }
}

fun undetected4(): String {
    val x: String? = null
    return x.let { y ->
        "hi $y"
    }
}"#, 4);
    typed_case!(reports_when_tostring_is_an_argument, "", r#"class Foo {
    fun bar(value: String?) {}
}

fun test(foo: Foo, x: Int?) {
    foo.bar(x.toString())
}"#, 1);
}
