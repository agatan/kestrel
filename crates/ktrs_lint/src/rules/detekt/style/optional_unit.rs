//! Port of detekt OptionalUnit (detekt contributors, Apache-2.0), v2.0.0-alpha.6.
//! Modified: translated to Rust.
use crate::psi::Psi;
use crate::rules::detekt::typed_util::is_used_as_expression;
use ktrs_semantic::{Semantic, TypeKind};
use ktrs_syntax::{kind::SyntaxKind::*, NodeId, SyntaxTree};
crate::simple_typed_rule!(
    OptionalUnit,
    "OptionalUnit",
    "style",
    "Return type of `Unit` is unnecessary and can be safely removed.",
    false,
    |ctx, sem, _meta| {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            let issue = if let Some(tr) = t.type_reference(f) {
                if t.node_text(tr) != "Unit" {
                    continue;
                }
                if let Some(e) = t.body_expression(f).filter(|_| !t.has_block_body(f)) {
                    let generic = sem
                        .call(e)
                        .and_then(|c| c.symbol().return_type())
                        .is_some_and(|ty| matches!(ty.kind(), TypeKind::TypeParameter { .. }));
                    let nothing = sem.expression_type(e).is_some_and(|ty| ty.is_nothing());
                    if generic != nothing {
                        continue;
                    }
                    if sem.explicit_api_mode_active() && t.is_public(f) {
                        continue;
                    }
                }
                Some(tr)
            } else if !t.is_override(f) {
                t.body_expression(f)
                    .filter(|e| t.kind(*e) == REFERENCE_EXPRESSION && t.node_text(*e) == "Unit")
            } else {
                None
            };
            if let Some(issue) = issue {
                ctx.report(issue, format!("The function {} defines a return type of Unit. This is unnecessary and can safely be removed.", t.name(f).unwrap_or("null")));
            }
        }
        for &b in ctx.nodes(BLOCK) {
            let statements = t.block_statements(b);
            let Some(&last) = statements.last() else {
                continue;
            };
            for (index, &s) in statements.iter().enumerate() {
                if t.kind(s) != REFERENCE_EXPRESSION || t.node_text(s) != "Unit" {
                    continue;
                }
                if s != last
                    || !is_used_as_expression(t, sem, s)
                    || index
                        .checked_sub(1)
                        .and_then(|i| statements.get(i))
                        .is_some_and(|prev| {
                            sem.expression_type(*prev).is_some_and(|ty| ty.is_unit())
                                && can_be_value(t, sem, *prev)
                        })
                {
                    ctx.report(
                        b,
                        "A single Unit expression is unnecessary and can safely be removed.",
                    );
                }
            }
        }
    }
);
fn can_be_value(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> bool {
    match t.kind(e) {
        IF => t
            .first_child_of_kind(e, ELSE)
            .and_then(|e| t.container_expression(e))
            .is_some_and(|e| t.kind(e) != IF || can_be_value(t, sem, e)),
        WHEN => {
            t.children(e)
                .filter(|n| t.kind(*n) == WHEN_ENTRY)
                .last()
                .is_some_and(|entry| t.children(entry).any(|n| t.kind(n) == ELSE_KEYWORD))
                || sem.is_exhaustive_when(e)
        }
        _ => true,
    }
}
#[cfg(test)]
mod tests {
    use crate::typed_case;
    macro_rules! language_case {
        ($name:ident, $mode:expr, $code:expr, $n:expr) => {
            #[test]
            fn $name() {
                let code = crate::rules::detekt::test_util::trim_indent($code);
                let language = ktrs_resolve::session::LanguageVersionSettings {
                    explicit_api_mode: if $mode { ktrs_resolve::session::ExplicitApiMode::Strict } else { ktrs_resolve::session::ExplicitApiMode::Disabled },
                    ..Default::default()
                };
                let Some(issues) = crate::rules::detekt::test_util::lint_typed_files_with_language(
                    super::provider(),
                    "",
                    &code,
                    &[],
                    language,
                ) else {
                    return;
                };
                assert_eq!(
                    issues.len(),
                    $n,
                    "{:?}",
                    crate::rules::detekt::test_util::messages(&issues)
                );
            }
        };
    }

    typed_case!(
        should_report_when_a_function_has_an_explicit_unit_return_type,
        "",
        r#"fun foo(): Unit { }"#,
        1
    );
    typed_case!(
        should_not_report_when_a_function_has_a_non_unit_body_expression,
        "",
        r#"fun foo() = String"#,
        0
    );
    typed_case!(
        should_not_report_unit_return_type_in_overridden_function,
        "",
        r#"interface I {
    fun returnsUnit()
}
class C : I {
    override fun returnsUnit() = Unit
}"#,
        0
    );
    typed_case!(
        should_not_report_unit_reference,
        "",
        r#"fun returnsNothing(u: Unit, us: () -> String) {
    val u1 = u is Unit
    val u2: Unit = Unit
    val Unit = 1
    Unit.equals(null)
    val i: (Int) -> Unit = { _ -> }
}"#,
        0
    );
    typed_case!(
        should_report_unit_as_part_of_default_interface_implementations,
        "",
        r#"interface Foo {
    fun method(i: Int) = Unit
}"#,
        1
    );
    typed_case!(
        unused_as_an_expression,
        "",
        r#"fun test(i: Int, b: Boolean) {
    when (i) {
        0 -> println(1)
        else -> {
            if (b) {
                println(2)
            }
            Unit
        }
    }
}"#,
        1
    );
    typed_case!(
        used_as_an_expression_and_the_previous_expression_is_not_a_unit_type,
        "",
        r#"fun <T> T.foo() {
    println(this)
}

fun test(i: Int, b: Boolean) {
    when (i) {
        0 -> println(1)
        else -> {
            1
            Unit
        }
    }.foo()
}"#,
        0
    );
    typed_case!(
        used_as_an_expression_and_the_previous_expression_cannot_be_used_as_a_value,
        "",
        r#"fun <T> T.foo() {
    println(this)
}

fun test(i: Int, j: Int) {
    when (i) {
        0 -> println(1)
        else -> {
            if (j == 1) {
                println(2)
            } else if (j == 2) {
                println(3)
            } else if (j == 3) {
                println(4)
            }
            Unit
        }
    }.foo()
}"#,
        0
    );
    typed_case!(
        used_as_an_expression_and_the_previous_expression_cannot_be_used_as_a_value_2,
        "",
        r#"fun <T> T.foo() {
    println(this)
}

fun test(i: Int, j: Int) {
    when (i) {
        0 -> println(1)
        else -> {
            when (j) {
                1 -> println(2)
                2 -> println(3)
                3 -> println(4)
            }
            Unit
        }
    }.foo()
}"#,
        0
    );
    typed_case!(
        used_as_an_expression_and_the_previous_expression_can_be_used_as_a_value,
        "",
        r#"fun <T> T.foo() {
    println(this)
}

fun test(i: Int, j: Int) {
    when (i) {
        0 -> println(1)
        else -> {
            if (j == 1) {
                println(2)
            } else if (j == 2) {
                println(3)
            } else if (j == 3) {
                println(4)
            } else {
                println(5)
            }
            Unit
        }
    }.foo()
}"#,
        1
    );
    typed_case!(
        used_as_an_expression_and_the_previous_expression_can_be_used_as_a_value_2,
        "",
        r#"fun <T> T.foo() {
    println(this)
}

fun test(i: Int, j: Int) {
    when (i) {
        0 -> println(1)
        else -> {
            when (j) {
                1 -> println(2)
                2 -> println(3)
                3 -> println(4)
                else -> println(5)
            }
            Unit
        }
    }.foo()
}"#,
        1
    );
    typed_case!(
        used_as_an_expression_and_the_previous_expression_can_be_used_as_a_value_3,
        "",
        r#"fun <T> T.foo() {
    println(this)
}

enum class E { A, B }

fun test(i: Int, e: E) {
    when (i) {
        0 -> println(1)
        else -> {
            when (e) {
                E.A -> println(1)
                E.B -> println(2)
            }
            Unit
        }
    }.foo()
}"#,
        1
    );
    typed_case!(
        another_object_is_used_as_the_last_expression,
        "",
        r#"fun foo() {
    String
}"#,
        0
    );
    typed_case!(
        should_not_report_when_function_initializer_is_nothing,
        "",
        r#"fun test(): Unit = throw UnsupportedOperationException()"#,
        0
    );
    typed_case!(
        should_not_report_when_the_function_initializer_requires_a_type,
        "",
        r#"fun <T> foo(block: (List<T>) -> Unit): T {
    val list = listOf<T>()
    block(list)
    return list.first()
}

fun doFoo(): Unit = foo {}"#,
        0
    );
    typed_case!(
        should_report_when_the_function_initializer_takes_in_the_type_nothing,
        "",
        r#"fun <T> foo(block: (List<T>) -> Unit): T {
    val list = listOf<T>()
    block(list)
    return list.first()
}

fun doFoo(): Unit = foo<Nothing> {}"#,
        1
    );
    typed_case!(
        should_report_when_the_function_initializer_does_not_provide_a_different_type,
        "",
        r#"fun foo() {}

fun doFoo(): Unit = foo()"#,
        1
    );
    language_case!(
        should_report_when_a_function_has_an_explicit_unit_return_type_when_config_is_strict,
        true,
        r#"public fun foo(): Unit { }"#,
        1
    );
    language_case!(
        should_report_when_a_function_has_an_explicit_unit_return_type_when_config_is_warning,
        true,
        r#"fun foo(): Unit { }"#,
        1
    );
    language_case!(
        should_report_when_a_function_has_an_explicit_unit_return_type_when_config_is_disabled,
        false,
        r#"fun foo(): Unit { }"#,
        1
    );
    language_case!(should_not_report_when_a_function_has_expression_with_unit_return_type_when_config_is_strict, true, r#"public fun foo(): Unit = println("")"#, 0);
    language_case!(should_not_report_when_a_function_has_expression_with_unit_return_type_when_config_is_warning, true, r#"fun foo(): Unit = println("")"#, 0);
    language_case!(should_report_private_when_a_function_has_expression_with_unit_return_type_when_config_is_strict, true, r#"private fun foo(): Unit = println("")"#, 1);
    language_case!(should_report_private_when_a_function_has_expression_with_unit_return_type_when_config_is_strict_2, true, r#"internal fun foo(): Unit = println("")"#, 1);
    language_case!(should_report_private_and_internal_when_a_function_has_expression_with_unit_return_type_when_config_is_warning, true, r#"private fun foo(): Unit = println("")"#, 1);
    language_case!(should_report_private_and_internal_when_a_function_has_expression_with_unit_return_type_when_config_is_warning_2, true, r#"internal fun foo(): Unit = println("")"#, 1);

    typed_case!(
        should_report_functions_returning_unit,
        "",
        r#"fun returnsUnit1(): Unit {
    fun returnsUnitNested(): Unit {
        return Unit
    }
    return Unit
}
fun returnsUnit2() = Unit"#,
        3
    );
    typed_case!(
        should_report_the_correct_function_violation_message,
        "",
        r#"fun returnsUnit1(): Unit {
    fun returnsUnitNested(): Unit {
        return Unit
    }
    return Unit
}
fun returnsUnit2() = Unit"#,
        3
    );
    typed_case!(
        should_report_lone_unit_statement,
        "",
        r#"fun returnsNothing() {
    Unit
    val i: (Int) -> Unit = { _ -> Unit }
    if (true) { Unit }
}
class A { init { Unit } }"#,
        4
    );
    typed_case!(
        should_report_the_correct_lone_unit_violation_message,
        "",
        r#"fun returnsNothing() {
    Unit
    val i: (Int) -> Unit = { _ -> Unit }
    if (true) { Unit }
}
class A { init { Unit } }"#,
        4
    );
}
