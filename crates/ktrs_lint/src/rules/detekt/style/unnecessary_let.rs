//! Port of detekt UnnecessaryLet (detekt contributors, Apache-2.0), v2.0.0-alpha.6.
//! Modified: translated to Rust.
use crate::psi::Psi;
use crate::rules::detekt::typed_util::{is_calling, is_used_as_expression};
use ktrs_semantic::Semantic;
use ktrs_syntax::{kind::SyntaxKind::*, NodeId, SyntaxTree};

crate::simple_typed_rule!(
    UnnecessaryLet,
    "UnnecessaryLet",
    "style",
    "The `let` usage is unnecessary.",
    false,
    |ctx, sem, _meta| {
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if !is_calling(sem, call, &["kotlin.let"]) {
                continue;
            }
            let lambda = t
                .lambda_arguments(call)
                .first()
                .and_then(|a| t.lambda_argument_expression(*a));
            let count = lambda.map(|l| count_references(t, sem, l)).unwrap_or(0);
            if count > 1 {
                continue;
            }
            let q = t.parent(call).filter(|p| {
                matches!(
                    t.kind(*p),
                    DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
                )
            });
            if q.is_some_and(|p| t.kind(p) == SAFE_ACCESS_EXPRESSION) {
                if let Some(lambda) = lambda {
                    let q = q.unwrap();
                    let receiver_used = !(t.parent(q).is_none_or(|p| t.kind(p) == BLOCK)
                        && !is_used_as_expression(t, sem, q));
                    if count == 0 && !receiver_used {
                        ctx.report(call, "let expression can be replaced with a simple if");
                    } else if count == 1 && can_replace(t, lambda) {
                        ctx.report(call, "let expression can be omitted");
                    }
                }
            } else {
                let in_chains = q.is_some_and(|q| {
                    t.parent(q).is_some_and(|p| {
                        matches!(t.kind(p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
                    }) || t.receiver_expression(q).is_some_and(|r| {
                        matches!(t.kind(r), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
                    })
                });
                if count == 0 || lambda.is_some_and(|l| can_replace(t, l)) || !in_chains {
                    ctx.report(call, "let expression can be omitted");
                }
            }
        }
    }
);
fn count_references(t: &SyntaxTree, sem: Semantic<'_>, lambda: NodeId) -> usize {
    let Some(f) = t.function_literal(lambda) else {
        return 0;
    };
    let Some(b) = t.first_child_of_kind(f, BLOCK) else {
        return 0;
    };
    let parameters = t.value_parameters(f);
    let mut symbols = Vec::new();
    if let Some(&p) = parameters.first() {
        let entries = t
            .descendants(p)
            .filter(|n| t.kind(*n) == DESTRUCTURING_DECLARATION_ENTRY)
            .collect::<Vec<_>>();
        if entries.is_empty() {
            symbols.extend(sem.declaration(p).map(|s| s.handle));
        } else {
            symbols.extend(
                entries
                    .into_iter()
                    .filter_map(|n| sem.declaration(n).map(|s| s.handle)),
            );
        }
    } else if let Some(s) = sem.declaration(f) {
        symbols.extend(s.value_parameters().first().and_then(|p| p.symbol));
    }
    t.descendants(b)
        .filter(|n| {
            t.kind(*n) == REFERENCE_EXPRESSION
                && sem
                    .reference(*n)
                    .is_some_and(|s| symbols.contains(&s.handle))
        })
        .count()
}
fn can_replace(t: &SyntaxTree, lambda: NodeId) -> bool {
    let Some(f) = t.function_literal(lambda) else {
        return false;
    };
    let Some(b) = t.first_child_of_kind(f, BLOCK) else {
        return false;
    };
    let statements = t.block_statements(b);
    let [mut root] = statements[..] else {
        return false;
    };
    if !matches!(
        t.kind(root),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
    ) {
        return false;
    }
    while matches!(
        t.kind(root),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION
    ) {
        let Some(r) = t.receiver_expression(root) else {
            return false;
        };
        root = r;
    }
    let parameters = t.value_parameters(f);
    if let Some(&p) = parameters.first() {
        t.name(p).is_some_and(|name| name == t.node_text(root))
            || t.descendants(p)
                .filter(|n| t.kind(*n) == DESTRUCTURING_DECLARATION_ENTRY)
                .any(|n| t.name(n) == Some(t.node_text(root)))
    } else {
        t.node_text(root) == "it"
    }
}
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_1,
        "",
        r#"fun f() {
    val a: Int = 1
    a.let { it.plus(1) }
    a.let { that -> that.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_2,
        "",
        r#"fun f() {
    val a: Int? = null
    a?.let { it.plus(1) }
    a?.let { that -> that.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_3,
        "",
        r#"fun f() {
    val a: Int? = null
    a?.let { it?.plus(1) }
    a?.let { that -> that?.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_4,
        "",
        r#"fun f() {
    val a: Int? = null
    a?.let { that -> that.plus(1) }?.let { it.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_5,
        "",
        r#"fun f() {
    val a: Int = 1
    a.let { 1.plus(1) }
    a.let { that -> 1.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_6,
        "",
        r#"fun f() {
    val a: Int = 1
    val x = a.let { 1.plus(1) }
    val y = a.let { that -> 1.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_replaced_with_an_if,
        "",
        r#"fun f() {
    val a: Int? = null
    a?.let { 1.plus(1) }
    a?.let { that -> 1.plus(1) }
}"#,
        2
    );
    typed_case!(
        reports_unnecessary_lets_that_can_be_changed_to_ordinary_method_call_7,
        "",
        r#"fun f() {
    val a: Int? = null
    a.let { print(it) }
    a.let { that -> print(that) }
}"#,
        2
    );
    typed_case!(
        reports_use_of_let_without_the_safe_call_operator_when_we_use_an_argument,
        "",
        r#"fun f() {
    val f: (Int?) -> Boolean = { true }
    val a: Int? = null
    a.let(f)
}"#,
        1
    );
    typed_case!(
        does_not_report_lets_used_for_function_calls_1,
        "",
        r#"fun f() {
    val a: Int? = null
    a?.let { print(it) }
    a?.let { that -> 1.plus(that) }
}"#,
        0
    );
    typed_case!(
        does_not_report_lets_used_for_function_calls_2,
        "",
        r#"fun f() {
    val a: Int? = null
    a?.let { that -> 1.plus(that) }?.let { print(it) }
}"#,
        0
    );
    typed_case!(
        does_not_report_can_be_replaced_by_if_because_you_will_need_an_else_too,
        "",
        r#"fun f() {
    val a: Int? = null
    val x = a?.let { 1.plus(1) }
    val y = a?.let { that -> 1.plus(1) }
}"#,
        0
    );
    typed_case!(
        does_not_report_a_let_where_returned_value_is_used_2987,
        "",
        r#"fun f() {
    val a = listOf<List<String>?>(listOf(""))
        .map { list -> list?.let { it + it } }
}"#,
        0
    );
    typed_case!(
        does_not_report_use_of_let_with_the_safe_call_operator_when_we_use_an_argument,
        "",
        r#"fun f() {
    val f: (Int?) -> Boolean = { true }
    val a: Int? = null
    a?.let(f)
}"#,
        0
    );
    typed_case!(
        does_not_report_lets_with_lambda_body_containing_more_than_one_statement,
        "",
        r#"fun f() {
    val a: Int? = null
    val b: Int = 1
    b.let {
        it.plus(1)
        it.plus(2)
    }
    a?.let {
        it.plus(1)
        it.plus(2)
    }
    a?.let {
        it.plus(1)
        print(2)
    }
    b.let { that ->
        that.plus(1)
        that.plus(2)
    }
    a?.let { that ->
        that.plus(1)
        that.plus(2)
    }
    a?.let { that ->
        1.plus(that)
    }
    ?.let {
        it.plus(1)
        it.plus(2)
    }
}"#,
        0
    );
    typed_case!(
        does_not_report_lets_with_lambda_body_containing_more_than_one_statement_with_one_ref_count,
        "",
        r#"fun f() {
    val a: Int? = if (System.currentTimeMillis() > 0) 1 else null
    a?.let {
        it.plus(1)
        print(2)
    }
}"#,
        0
    );
    typed_case!(
        does_not_report_lets_where_it_is_used_multiple_times,
        "",
        r#"fun f() {
    val a: Int? = null
    val b: Int = 1
    a?.let { it.plus(it) }
    b.let { it.plus(it) }
    a?.let { foo -> foo.plus(foo) }
    b.let { foo -> foo.plus(foo) }
}"#,
        0
    );
    typed_case!(
        does_not_report_let_when_parameters_are_used_more_than_once,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo) {
    foo.let { (a, b) -> a + b }
}"#,
        0
    );
    typed_case!(
        does_not_report_let_with_a_safe_call_when_a_parameter_is_used_more_than_once,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo) {
    foo.let { (a, _) -> a + a }
}"#,
        0
    );
    typed_case!(
        does_not_report_let_when_parameters_with_types_are_used_more_than_once,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo) {
    foo.let { (a: Int, b: Int) -> a + b }
}"#,
        0
    );
    typed_case!(
        reports_let_when_parameters_are_used_only_once,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo) {
    foo.let { (a, _) -> a }
}"#,
        1
    );
    typed_case!(
        reports_let_with_a_safe_call_when_parameters_are_used_only_once,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo?) {
    foo?.let { (_, b) -> b.plus(1) }
}"#,
        1
    );
    typed_case!(
        reports_let_when_parameters_are_not_used,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo) {
    foo.let { (_, _) -> 0 }
}"#,
        1
    );
    typed_case!(
        reports_let_with_a_safe_call_when_parameters_are_not_used,
        "",
        r#"data class Foo(val a: Int, val b: Int)

fun test(foo: Foo?) {
    foo?.let { (_, _) -> 0 }
}"#,
        1
    );
    typed_case!(
        reports_when_implicit_parameter_isn_t_used,
        "",
        r#"fun test(value: Int?) {
    value?.let {
        listOf(1).map { it }
    }
}"#,
        1
    );
    typed_case!(
        does_not_report_when_an_implicit_parameter_is_used_in_an_inner_lambda,
        "",
        r#"fun callMe(callback: () -> Unit) {
    callback()
}

fun test(value: Int?) {
    value?.let {
        callMe {
            println(it)
        }
    }
}"#,
        0
    );
    typed_case!(
        does_not_report_lets_with_invoke_operator_calls,
        "",
        r#"fun f(callback: ((Int) -> Int)?) {
    callback?.let { that ->
        that(42)
    }
}"#,
        0
    );
    typed_case!(
        does_not_report_when_let_call_in_call_chains,
        "",
        r#"fun test(list: List<Any?>) {
    list
        .filterNotNull()
        .let { @Suppress("UNCHECKED_CAST") (it as List<String>) }
        .single()

    list
        .let { @Suppress("UNCHECKED_CAST") (it as List<String?>) }
        .single()

    list
        .filterNotNull()
        .let { println(it) }
}"#,
        0
    );
    typed_case!(
        reports_when_let_call_in_call_chains,
        "",
        r#"fun test(list: List<String?>) {
    list
        .filterNotNull()
        .let { it.toInt() }
}

fun List<String>.toInt(): List<Int> = mapNotNull { it.toIntOrNull() }"#,
        1
    );
    typed_case!(
        does_not_report_nested_nullable_properties_used_with_safe_operator_6373,
        "",
        r#"class Dialog(val window: Int?)
val dialog: Dialog? = null
fun test() {
    dialog?.window?.let {
        println(it)
    }
}"#,
        0
    );
    typed_case!(
        reports_nested_nullable_properties_6373,
        "",
        r#"class Dialog(val window: Int?)
val dialog: Dialog? = null
fun test() {
    dialog?.let {
        it.window?.let {
            println(it)
        }
    }
}"#,
        1
    );
    typed_case!(
        does_not_report_nested_nullable_properties_when_multiple_expression_are_present,
        "",
        r#"class Dialog(val window: Int?)
val dialog: Dialog? = null
fun test() {
    dialog?.let {
        it.window?.let {
            val a = it + 1
            println(a)
        }
        println(it.window)
    }
}"#,
        0
    );
    typed_case!(
        reports_nested_nullable_properties_when_first_let_add_more_chain,
        "",
        r#"class Dialog(val window: Int?)
val dialog: Dialog? = null
fun test() {
    dialog?.let {
        it.window?.inc()?.let {
            println(it)
        }
    }
}"#,
        1
    );
    typed_case!(
        does_not_reports_nested_nullable_properties_when_first_let_calls_a_fun,
        "",
        r#"class Dialog(val window: Int?)
val dialog: Dialog? = null
fun inc(value: Int?) = value?.let { it + 1 }
fun test() {
    dialog?.let {
        inc(it.window)?.let { window ->
            println(window)
        }
    }
    dialog?.window?.inc()?.let { println(it) }
}"#,
        0
    );
    typed_case!(
        reports_double_nested_nullable_properties,
        "",
        r#"class Dialog(val window: Int?)
class ParentDialog(val dialog: Dialog?)
val parentDialog: ParentDialog? = null
fun test() {
    parentDialog?.let {
        it.dialog?.let { dialog ->
            dialog.window?.let {
                println(it)
            }
        }
    }
}"#,
        2
    );
}
