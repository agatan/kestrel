//! Port of detekt UnnecessaryBracesAroundTrailingLambda and its IDE inspection helper
//! (detekt contributors, Apache-2.0), v2.0.0-alpha.6. Modified: translated to Rust.
use crate::psi::Psi;
use ktrs_semantic::{Semantic, Type, TypeKind};
use ktrs_syntax::{kind::SyntaxKind::*, NodeId, SyntaxTree};

crate::simple_typed_rule!(
    UnnecessaryBracesAroundTrailingLambda,
    "UnnecessaryBracesAroundTrailingLambda",
    "style",
    "Braces around trailing lambda is unnecessary.",
    false,
    |ctx, sem, _meta| {
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if should_report(ctx.tree, sem, call) {
                let issue = ctx
                    .tree
                    .callee_expression(call)
                    .filter(|n| ctx.tree.kind(*n) == REFERENCE_EXPRESSION)
                    .unwrap_or(call);
                ctx.report(issue, "Braces around trailing lambda can be removed.");
            }
        }
    }
);

fn unpack(t: &SyntaxTree, mut n: NodeId) -> Option<NodeId> {
    loop {
        match t.kind(n) {
            LAMBDA_EXPRESSION => return Some(n),
            PARENTHESIZED | LABELED_EXPRESSION | ANNOTATED_EXPRESSION => {
                n = t.last_expression_child(n)?
            }
            _ => return None,
        }
    }
}
fn eligible_type(ty: Type<'_>) -> bool {
    ty.is_function_type() || matches!(ty.kind(), TypeKind::TypeParameter { .. })
}
fn should_report(t: &SyntaxTree, sem: Semantic<'_>, call: NodeId) -> bool {
    if t.ancestors(call)
        .any(|p| t.kind(p) == DELEGATED_SUPER_TYPE_ENTRY)
        || !t.lambda_arguments(call).is_empty()
    {
        return false;
    }
    let args = t.value_arguments(call);
    let Some(&last) = args.last() else {
        return false;
    };
    if t.argument_name(last).is_some() {
        return false;
    }
    let Some(lambda) = t.argument_expression(last).and_then(|n| unpack(t, n)) else {
        return false;
    };
    if t.ancestors(lambda)
        .take_while(|n| *n != last)
        .filter(|n| t.kind(*n) == LABELED_EXPRESSION)
        .count()
        > 1
    {
        return false;
    }
    let lambda_count = args
        .iter()
        .filter(|a| {
            t.argument_expression(**a)
                .and_then(|e| unpack(t, e))
                .is_some()
        })
        .count();
    if lambda_count > 1 {
        return false;
    }
    let Some(callee) = t.callee_expression(call) else {
        return false;
    };
    if t.kind(callee) != REFERENCE_EXPRESSION {
        return true;
    }
    let refs = args
        .iter()
        .filter(|a| {
            t.argument_expression(**a)
                .is_some_and(|e| t.kind(e) == CALLABLE_REFERENCE_EXPRESSION)
        })
        .count();
    let Some(c) = sem.call(callee) else {
        return false;
    };
    let params = if c.kind() == ktrs_semantic::CallKind::VariableAccess {
        // Analysis API resolves the callee name to the function-valued variable, while the
        // call itself resolves to invoke. Its function type preserves suspension and arguments.
        let Some(ty) = c.symbol().return_type() else {
            return false;
        };
        let mut args = ty
            .arguments()
            .into_iter()
            .filter_map(|a| a.ty())
            .map(|h| sem.ty(h))
            .collect::<Vec<_>>();
        args.pop();
        args
    } else {
        let params = c.symbol().value_parameters();
        if params.last().is_none_or(|p| p.vararg_element.is_some()) {
            return false;
        }
        params.into_iter().map(|p| sem.ty(p.ty)).collect()
    };
    params.last().is_some_and(|p| eligible_type(*p))
        && params.iter().filter(|p| eligible_type(**p)).count() == lambda_count + refs
}

#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        does_not_report_when_lambda_inside_braces_is_used_in_class_delegation,
        "",
        r#"interface I
class C1(s: String, f: (String) -> String) : I
class C2 : I by C1("", { "" })"#,
        0
    );
    typed_case!(
        does_report_when_lambda_inside_braces_is_used_for_function_param,
        "",
        r#"fun foo(p: (Int, () -> Int) -> Unit) {
    p(1, { 2 })
}"#,
        1
    );
    typed_case!(
        does_not_report_when_trailing_lambda_is_used_for_function_param,
        "",
        r#"fun foo(p: (Int, () -> Int) -> Unit) {
    p(1) { 2 }
}"#,
        0
    );
    typed_case!(
        does_not_report_when_trailing_lambda_is_not_possible_for_function_param,
        "",
        r#"fun foo(p: (Int, Int) -> Unit) {
    p(1, 2)
}"#,
        0
    );
    typed_case!(
        does_report_when_lambda_inside_braces_is_used_for_lambda_param_with_suspending_lambda,
        "",
        r#"fun foo(p: (Int, suspend () -> Int) -> Unit) {
    p(1, { 2 })
}"#,
        1
    );
    typed_case!(does_not_report_when_trailing_lambda_is_used_for_function_lambda_param_with_suspending_lambda, "", r#"fun foo(p: (Int, suspend () -> Int) -> Unit) {
    p(1) { 2 }
}"#, 0);
    typed_case!(
        does_when_lambda_inside_braces_is_used_for_function_suspending_lambda_param,
        "",
        r#"suspend fun foo(p: suspend (Int, () -> Int) -> Unit) {
    p(1, { 2 })
}"#,
        1
    );
    typed_case!(
        does_not_report_when_trailing_lambda_is_used_for_function_suspending_lambda_param,
        "",
        r#"suspend fun foo(p: suspend (Int, () -> Int) -> Unit) {
    p(1) { 2 }
}"#,
        0
    );
    typed_case!(
        does_report_when_lambda_inside_braces_is_used_for_ctor,
        "",
        r#"class A(block: () -> Unit)
fun foo() = A({ println() })"#,
        1
    );
    typed_case!(
        does_not_report_when_trailing_lambda_is_used_for_ctor,
        "",
        r#"class A(block: () -> Unit)
fun foo() = A { println() }"#,
        0
    );
    typed_case!(
        does_not_report_when_trailing_lambda_is_used_without_braces,
        "",
        r#"fun foo() {
    bar() { it }
}

fun bar(b: (Int) -> Int) {
    b(1)
}"#,
        0
    );
    typed_case!(
        does_not_report_when_first_and_second_lambda_is_present,
        "",
        r#"fun foo() {
    bar({ it }) { it }
}

fun bar(p1: (Int) -> Int, p2: (Int) -> Int) {}"#,
        0
    );
    typed_case!(
        does_not_report_when_removing_braces_changes_the_code,
        "",
        r#"fun test(a: (String) -> Unit = {}, b: (String) -> Unit = {}) {
    a("a")
    b("b")
}

fun foo() {
    test({ })
}"#,
        0
    );
    typed_case!(
        does_not_report_when_second_lambda_can_be_moved_out_of_the_braces,
        "",
        r#"fun test(a: (String) -> Unit = {}, b: (String) -> Unit = {}) {
    a("a")
    b("b")
}

fun foo() {
    test({ }, { }) // Don't flag it as IDE also doesn't flag it and trailing lambda might look more complicated in this case
}"#,
        0
    );
    typed_case!(
        does_not_report_first_lambda_can_not_be_moved_out_of_the_braces,
        "",
        r#"fun foo() {
    bar({ it })
}

fun bar(b: (Int) -> Int, option: Int = 0) {}"#,
        0
    );
    typed_case!(
        does_report_second_lambda_with_label_can_be_moved_out_of_the_braces,
        "",
        r#"fun foo() {
    bar(2, l@{ it })
}

fun bar(a: Int, b: (Int) -> Int) {
    b(a)
}"#,
        1
    );
    typed_case!(
        does_report_lambda_with_multiline_expression_can_be_moved_out_of_the_braces,
        "",
        r#"fun foo() {
    bar(2, {
        val x = 3
        it * x
    })
}

fun bar(a: Int, b: (Int) -> Int) {
    b(a)
}"#,
        1
    );
    typed_case!(
        does_not_report_named_lambda_with_label_which_can_be_moved_out_of_the_braces,
        "",
        r#"fun foo() {
    bar(name1 = 3, name2 = 2, name3 = 1, name4 = { it })
}

fun bar(name1: Int, name2: Int, name3: Int, name4: (Int) -> Int): Int {
    return name4(name1) + name2 + name3
}"#,
        0
    );
    typed_case!(
        does_report_when_lambda_returned_from_fun_can_have_trailing_lambda,
        "",
        r#"fun bar() {
    foo { "one" } ({ "two" })
}

fun foo(a: () -> String): (() -> String) -> Unit {
    return { }
}"#,
        1
    );
    typed_case!(
        does_not_report_when_lambda_returned_from_fun_is_using_trailing_lambda,
        "",
        r#"fun bar() {
    foo { "one" }() { "two" }
}

fun foo(a: () -> String): (() -> String) -> Unit {
    return { }
}"#,
        0
    );
    typed_case!(
        does_report_when_suspend_lambda_inside_braces,
        "",
        r#"fun runSuspend(block: suspend () -> Unit) {}

fun println() {}

fun usage() {
    runSuspend({ println() })
}"#,
        1
    );
    typed_case!(
        does_not_report_when_suspend_lambda_using_trailing_syntax,
        "",
        r#"fun runSuspend(block: suspend () -> Unit) {}

fun println() {}

fun usage() {
    runSuspend { println() }
}"#,
        0
    );
    typed_case!(
        does_report_generic_param_lambda_has_braces_around_it,
        "",
        r#"fun <T> foo(t: T) {}

fun test() {
    foo({ "a" })
}"#,
        1
    );
    typed_case!(
        does_not_report_when_last_parameter_is_vararg_6593,
        "",
        r#"fun foo(f: () -> Unit, vararg x: Unit) = f()
fun test() {
    foo({})
}"#,
        0
    );
    typed_case!(
        does_not_report_when_lambdas_is_vararg_8638,
        "",
        r#"fun foo(vararg mappers: () -> Unit) = mappers.map { it() }
fun test() {
    foo({})
}"#,
        0
    );
}
