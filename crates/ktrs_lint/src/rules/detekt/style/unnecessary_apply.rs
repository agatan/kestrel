//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnnecessaryApply.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(UnnecessaryApply, "UnnecessaryApply", "style", "The `apply` usage is unnecessary and can be removed.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        if t.callee_expression(call).map(|c| t.node_text(c)) != Some("apply") {
            continue;
        }
        if is_calling(sem, call, &["kotlin.apply"]) && has_only_one_member_access_statement(t, sem, call) && !receiver_is_used(t, sem, call) {
            let message = if t.parent(call).is_some_and(|p| t.kind(p) == SAFE_ACCESS_EXPRESSION) {
                "apply can be replaced with let or an if"
            } else {
                "apply expression can be omitted"
            };
            ctx.report(call, message);
        }
    }
});

fn has_only_one_member_access_statement(t: &ktrs_syntax::SyntaxTree, sem: ktrs_semantic::Semantic<'_>, call: ktrs_syntax::NodeId) -> bool {
    let Some(lambda) = t.lambda_arguments(call).first().and_then(|a| t.lambda_argument_expression(*a)) else { return false };
    let Some(body) = t.function_literal(lambda).and_then(|f| t.first_child_of_kind(f, BLOCK)) else { return false };
    let statements = t.block_statements(body);
    let [mut single] = statements[..] else { return false };
    if t.kind(single) == BINARY_EXPRESSION {
        if !matches!(t.operation_token(single), Some(EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ)) {
            return false;
        }
        // For an assignment only the members on the left side count.
        let Some(left) = t.binary_left(single) else { return false };
        single = left;
    } else if !matches!(t.kind(single), THIS_EXPRESSION | REFERENCE_EXPRESSION | DOT_QUALIFIED_EXPRESSION | CALL_EXPRESSION | ARRAY_ACCESS_EXPRESSION) {
        // `KtReferenceExpression` covers simple names, calls and array accesses.
        return false;
    }
    let Some(lambda_symbol) = t.function_literal(lambda).and_then(|f| sem.declaration(f)) else { return false };
    let mut uses = 0;
    for n in std::iter::once(single).chain(t.descendants(single)) {
        if t.kind(n) != REFERENCE_EXPRESSION {
            continue;
        }
        // `this` (the name reference inside a `this` expression) or a call on the implicit receiver.
        let owner = match t.parent(n).filter(|p| t.kind(*p) == THIS_EXPRESSION) {
            Some(this) => sem.this_owner(this),
            None => sem.call(n).and_then(|c| c.implicit_receiver()),
        };
        if owner.is_some_and(|o| matches!(o, ktrs_semantic::ReceiverOwner::ExtensionReceiverOf(s) if s == lambda_symbol.handle)) {
            uses += 1;
        }
    }
    uses == 1
}

/// detekt-psi-utils `KtCallExpression.receiverIsUsed()`.
fn receiver_is_used(t: &ktrs_syntax::SyntaxTree, sem: ktrs_semantic::Semantic<'_>, call: ktrs_syntax::NodeId) -> bool {
    let Some(q) = t.parent(call).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)) else { return true };
    let scope = t.parent(q);
    !((scope.is_none() || scope.is_some_and(|s| t.kind(s) == BLOCK)) && !is_used_as_expression(t, sem, q))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnnecessaryApplySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(reports_an_apply_on_non_nullable_type, "", r#"fun f() {
    val a: Int = 0
    a.apply {
        plus(1)
    }
}"#, ["apply expression can be omitted"]);
    typed_messages!(reports_an_apply_on_nullable_type, "", r#"fun f() {
    val a: Int? = null
    // Resolution: we can't say here if plus is on 'this' or just a side effect when a is not null
    // However such cases should be better handled with an if-null check instead of misusing apply
    a?.apply {
        plus(1)
    }
}"#, ["apply can be replaced with let or an if"]);
    typed_case!(reports_a_false_negative_apply_on_nullable_type_1485, "", r#"val a: Any? = Any()
fun Any.b() = Unit

fun main() {
    a?.apply {
        b()
    }
}"#, 1);
    typed_case!(does_not_report_an_apply_with_lambda_block, "", r#"fun f() {
    val a: Int? = null
    a?.apply({
        plus(1)
    })
}"#, 0);
    typed_case!(does_not_report_single_statement_in_apply_used_as_function_argument, "", r#"fun b(i: Int?) {}

fun main() {
    val a: Int? = null
    b(a.apply {
        toString()
    })
}"#, 0);
    typed_case!(does_not_report_single_assignment_statement_in_apply_used_as_function_argument_1517, "", r#"class C {
    var prop = 0
}

fun main() {
    val list = ArrayList<C>()
    list.add(
        if (true) {
            C().apply {
                prop = 1
            }
        } else {
            C()
        }
    )
}"#, 0);
    typed_case!(does_not_report_if_result_of_apply_is_used_2938, "", r#"fun main() {
    val a = listOf(mutableListOf(""))
                .map { it.apply { add("") } }
}"#, 0);
    typed_case!(does_not_report_applies_with_lambda_body_containing_more_than_one_statement, "", r#"fun b(i: Int?) {}

fun main() {
    val a: Int? = null
    a?.apply {
        plus(1)
        plus(2)
    }
    a?.apply {
        plus(1)
        plus(2)
    }
    b(1.apply {
        plus(1)
        plus(2)
    })
}"#, 0);
    typed_case!(reports_when_lambda_has_a_dot_qualified_expression, "", r#"fun test(foo: Foo) {
    foo.apply {
        bar.bar()
    }
}

class Foo(val bar: Bar)

class Bar {
    fun bar() {}
}"#, 1);
    typed_case!(reports_when_lambda_has_a_dot_qualified_expression_which_has_this_receiver, "", r#"fun test(foo: Foo) {
    foo.apply {
        this.bar.bar()
    }
}

class Foo(val bar: Bar)

class Bar {
    fun bar() {}
}"#, 1);
    typed_case!(reports_when_lambda_has_a_this_expression, "", r#"fun test() {
    "foo".apply {
        this
    }
}"#, 1);
    typed_case!(reports_apply_with_a_single_assignment_whose_result_is_unused, "", r#"class C {
    var prop = 0
}

fun main() {
    val c = C()
    c.apply {
        prop = 1
    }
}"#, 1);
    typed_case!(does_not_report_apply_with_a_single_assignment_whose_result_is_used, "", r#"class C {
    var prop = 0
}

fun main() {
    val c = C().apply {
        prop = 1
    }
}"#, 0);
    typed_case!(is_used_within_an_assignment_expr_itself, "", r#"class C {
    fun f() = true
}

val a = C().apply { f() }"#, 0);
    typed_case!(is_used_as_return_type_of_extension_function, "", r#"class C(var prop: Int)

fun Int.f() = C(5).apply { prop = 10 }"#, 0);
    typed_case!(should_not_flag_apply_when_assigning_property_on_this, "", r#"class C(var prop: Int) {
    private val c by lazy {
        C(1).apply { prop = 3 }
    }
}"#, 0);
    typed_case!(should_not_report_apply_when_using_it_after_returning_something, "", r#"class C(var prop: Int)

fun f() = (C(5)).apply { prop = 10 }"#, 0);
    typed_case!(should_not_report_apply_usage_inside_safe_chained_expressions, "", r#"fun f() {
    val arguments = listOf(1,2,3)
        ?.map { it * 2 }
        ?.apply { if (true) 4 }
        ?: listOf(0)
}"#, 0);
    typed_case!(should_not_report_the_if_expression, "", r#"class C {
    fun has() = true
}

fun f() {
    C().apply {
        if (has()) {
            // actions
        }
    }
}"#, 0);
    typed_case!(should_report_reference_expressions, "", r#"class C {
    val prop = 5
}

fun f() {
    C().apply {
        prop
    }

    C().apply {
        this.prop
    }
}"#, 2);
    typed_case!(do_not_report_when_it_s_used_as_an_assignment, "", r#"class C {
    fun f() {}
}

fun main() {
    val c = if (5 >= 3) {
        C().apply { f() }
    } else {
        C()
    }
}"#, 0);
    typed_case!(do_not_report_when_it_s_used_as_the_last_statement_of_a_block_inside_lambda, "", r#"class C {
    fun f() {}
}

fun print(block: () -> C) {
    println(block())
}

fun main() {
    print {
        println("Does nothing")
        C().apply { f() }
    }
}"#, 0);
    typed_case!(do_not_report_when_lambda_has_multiple_member_references, "", r#"fun test(foo: Foo) {
    foo.apply {
        bar {
            baz = 2
        }
    }
}

class Foo {
    fun bar(f: () -> Unit) {
    }
    var baz = 1
}"#, 0);

}
