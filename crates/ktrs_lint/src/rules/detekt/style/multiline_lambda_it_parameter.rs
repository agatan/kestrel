//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/MultilineLambdaItParameter.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::psi::Psi;
use ktrs_syntax::kind::SyntaxKind::*;

crate::simple_typed_rule!(
    MultilineLambdaItParameter,
    "MultilineLambdaItParameter",
    "style",
    "Multiline lambdas should not use `it` as a parameter name.",
    false,
    |ctx, sem, _meta| {
        let t = ctx.tree;
        for &l in ctx.nodes(LAMBDA_EXPRESSION) {
            let Some(f) = t.function_literal(l) else {
                continue;
            };
            let Some(b) = t.first_child_of_kind(f, BLOCK) else {
                continue;
            };
            let statements = t.block_statements(b);
            if statements.is_empty()
                || statements.len() == 1 && !t.node_text(statements[0]).contains('\n')
            {
                continue;
            }
            let params = t.value_parameters(f);
            let explicit = params.iter().any(|p| t.name(*p) == Some("it"));
            let implicit = params.is_empty()
                && sem.declaration(f).is_some_and(|s| {
                    let handles = s
                        .value_parameters()
                        .into_iter()
                        .filter_map(|p| p.symbol)
                        .collect::<Vec<_>>();
                    t.descendants(b).any(|r| {
                        t.kind(r) == REFERENCE_EXPRESSION
                            && sem
                                .reference(r)
                                .is_some_and(|s| handles.contains(&s.handle))
                    })
                });
            if explicit {
                ctx.report(l,"The parameter name in a multiline lambda should not be an explicit `it`. Consider giving your parameter a readable and descriptive name.");
            } else if implicit {
                ctx.report(l,"The implicit `it` should not be used in a multiline lambda. Consider giving your parameter a readable and descriptive name.");
            }
        }
    }
);

// Port of MultilineLambdaItParameterSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        case_1_reports_when_parameter_name_is_implicit_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let {
                        listOf(it)
                        println(it)
                    }
                }
            "###,
        1
    );
    typed_case!(
        case_2_reports_when_parameter_name_is_explicit_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { it ->
                        listOf(it)
                        println(it)
                    }
                }
            "###,
        1
    );
    typed_case!(
        case_3_does_not_report_when_parameter_name_is_explicit_and_not_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { param ->
                        listOf(param)
                        println(param)
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_4_does_not_report_when_lambda_has_no_implicit_parameter_references,
        "",
        r###"
                fun foo(f: (Int) -> Unit) {}
                fun main() {
                    foo {
                        println(1)
                        println(2)
                        val it = 3
                        println(it)
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_5_does_not_report_when_parameter_name_is_an_implicit_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let {
                        listOf(it)
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_6_does_not_report_when_parameter_name_is_an_explicit_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { it ->
                        listOf(it)
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_7_does_not_report_when_parameter_name_is_explicit_and_not_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { param ->
                        listOf(param)
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_8_reports_when_statement_is_spanning_multiple_lines,
        "",
        r###"
                fun f() {
                    val digits = 1234.let {
                        check(it > 0) {
                            println("error")
                        }
                    }
                }
            "###,
        1
    );
    typed_case!(
        case_9_reports_when_statement_has_multiple_line_arguments,
        "",
        r###"
                data class Foo(val x: Int, val y: Int)
                
                fun f(i: Int?) {
                    val foo = i?.let {
                        Foo(
                            x = it,
                            y = 2
                        )
                    }
                }
            "###,
        1
    );
    typed_case!(
        case_10_reports_when_statement_has_multiple_line_calls,
        "",
        r###"
                fun test(strings: List<String>): List<String> {
                  return strings
                    .flatMap {
                      it
                        .reader()
                        .readLines()
                    }
                }
            "###,
        1
    );
    typed_case!(
        case_11_does_not_report_when_parameter_name_is_an_implicit_it_with_type_resolution,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { listOf(it) }
                }
            "###,
        0
    );
    typed_case!(
        case_12_does_not_report_when_parameter_name_is_an_implicit_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { listOf(it) }
                }
            "###,
        0
    );
    typed_case!(
        case_13_does_not_report_when_parameter_name_is_an_explicit_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { it -> listOf(it) }
                }
            "###,
        0
    );
    typed_case!(
        case_14_does_not_report_when_parameter_name_is_explicit_and_not_it,
        "",
        r###"
                fun f() {
                    val digits = 1234.let { param -> listOf(param) }
                }
            "###,
        0
    );
    typed_case!(
        case_15_does_not_report_when_statement_has_one_line_lambda_argument,
        "",
        r###"
                fun f() {
                    val digits = 1234.let {
                        check(it > 0) { println("error") }
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_16_reports_when_one_of_the_explicit_parameters_is_an_it,
        "",
        r###"
                fun f() {
                    val flat = listOf(listOf(1), listOf(2)).mapIndexed { index, it ->
                        println(it)
                        it + index
                    }
                }
            "###,
        1
    );
    typed_case!(
        case_17_does_not_report_when_none_of_the_explicit_parameters_is_an_it,
        "",
        r###"
                fun f() {
                    val lambda = { item: Int, that: String ->
                        println(item)
                        item.toString() + that
                    }
                }
            "###,
        0
    );
    typed_case!(
        case_18_does_not_report_when_there_is_no_parameter,
        "",
        r###"
                fun f() {
                    val string = StringBuilder().apply {
                        append("a")
                        append("b")
                    }
                }
            "###,
        0
    );
}
