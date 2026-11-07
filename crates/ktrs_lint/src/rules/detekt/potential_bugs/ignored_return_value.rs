//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/IgnoredReturnValue.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{invalid_config, JavaRegex};
use crate::rules::detekt::style::util_part1::path_glob_to_regex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IgnoredReturnValue",
            rule_set: "potential-bugs",
            description: "This call returns a value which is ignored",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let globs = |key: &str, default: &[&str]| -> Vec<JavaRegex> { config.str_list_or(key, default).iter().map(|g| path_glob_to_regex(meta, key, g)).collect() };
            Box::new(IgnoredReturnValue {
                meta: meta.clone(),
                restrict_to_config: config.bool_or("restrictToConfig", true),
                return_value_annotations: globs("returnValueAnnotations", &["CheckResult", "*.CheckResult", "CheckReturnValue", "*.CheckReturnValue"]),
                ignore_return_value_annotations: globs("ignoreReturnValueAnnotations", &["CanIgnoreReturnValue", "*.CanIgnoreReturnValue"]),
                return_value_types: globs("returnValueTypes", &["kotlin.Function*", "kotlin.sequences.Sequence", "kotlinx.coroutines.flow.*Flow", "java.util.stream.*Stream"]),
                ignore_function_call: config
                    .str_list_or("ignoreFunctionCall", &[])
                    .iter()
                    .map(|s| FunctionMatcher::from_signature(s).unwrap_or_else(|| invalid_config(meta, "ignoreFunctionCall", format!("{s} doesn't match a method signature"))))
                    .collect(),
            })
        },
    }
}

struct IgnoredReturnValue {
    meta: RuleMeta,
    restrict_to_config: bool,
    return_value_annotations: Vec<JavaRegex>,
    ignore_return_value_annotations: Vec<JavaRegex>,
    return_value_types: Vec<JavaRegex>,
    ignore_function_call: Vec<FunctionMatcher>,
}

impl Rule for IgnoredReturnValue {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &call in ctx.nodes(CALL_EXPRESSION) {
            let Some(function_call) = sem.call(call).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) else { continue };
            let symbol = function_call.symbol();
            let Some(return_type) = function_call.return_type() else { continue };
            if return_type.is_unit() || return_type.is_nothing() {
                continue;
            }
            if self.ignore_function_call.iter().any(|m| m.matches(sem, symbol)) {
                continue;
            }
            if call_is_used(t, sem, call, return_type) {
                continue;
            }
            // Annotations of the function and of its containing class. Java package annotations
            // (`package-info`) are not modeled by the resolver.
            let info = symbol.info();
            let mut annotations: Vec<String> = symbol.annotations().into_iter().map(|a| a.fq_name).collect();
            if let Some(class) = info.containing_class.as_deref().and_then(|c| sem.class_type(c)).and_then(|ty| ty.class_symbol()) {
                annotations.extend(class.annotations().into_iter().map(|a| a.fq_name));
            }
            let any_matches = |patterns: &[JavaRegex]| annotations.iter().any(|a| patterns.iter().any(|p| p.matches(a)));
            if any_matches(&self.ignore_return_value_annotations) {
                continue;
            }
            // `returnType !in returnValueTypes`: only class types count.
            let return_type_matches = match return_type.kind() {
                ktrs_semantic::TypeKind::Class { fq_name, .. } => self.return_value_types.iter().any(|p| p.matches(&fq_name)),
                _ => false,
            };
            if self.restrict_to_config && !return_type_matches && !any_matches(&self.return_value_annotations) {
                continue;
            }
            let text = t.callee_expression(call).map(|c| t.node_text(c)).unwrap_or_else(|| t.node_text(call));
            ctx.report(call, format!("The call {text} is returning a value that is ignored."));
        }
    }
}

/// `isUsedAsExpression(call, returnType)` of the rule.
fn call_is_used(t: &SyntaxTree, sem: Semantic<'_>, call: NodeId, return_type: ktrs_semantic::Type<'_>) -> bool {
    // A function-typed result invoked right away (`f()()`).
    if return_type.is_function_type() {
        let parent_call = t.strict_parent_of_kinds(call, &[CALL_EXPRESSION]);
        if parent_call.and_then(|p| t.callee_expression(p)).is_some_and(|c| t.deparenthesize(c) == call) {
            return true;
        }
    }
    if !is_used_as_expression(t, sem, call) {
        return false;
    }
    let lambda = t.strict_parent_of_kinds(call, &[FUNCTION_LITERAL]).and_then(|f| t.parent(f)).filter(|l| t.kind(*l) == LAMBDA_EXPRESSION);
    if let Some(lambda) = lambda {
        if is_lambda_result(t, call, lambda) {
            let parent_call = t
                .parent(lambda)
                .filter(|p| matches!(t.kind(*p), VALUE_ARGUMENT | LAMBDA_ARGUMENT))
                .and_then(|a| t.strict_parent_of_kinds(a, &[CALL_EXPRESSION]));
            let is_scope_function = parent_call.is_some_and(|c| is_calling(sem, c, &["kotlin.with", "kotlin.run", "kotlin.let"]));
            let parent_used = parent_call.is_some_and(|c| is_used_as_expression(t, sem, c));
            if is_scope_function && !parent_used {
                return false;
            }
        }
    }
    true
}

/// `isLambdaResult(lambda)`.
fn is_lambda_result(t: &SyntaxTree, call: NodeId, lambda: NodeId) -> bool {
    // `getQualifiedExpressionForSelectorOrThis()`.
    let mut statement = call;
    while let Some(p) = t.parent(statement).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) && t.selector_expression(*p) == Some(statement)) {
        statement = p;
    }
    if let Some(ret) = t.strict_parent_of_kinds(statement, &[RETURN]) {
        // The label resolves to the lambda: its own label (`l@{ ... }`) or the name of the call
        // it is passed to.
        let Some(label) = t.target_label(ret) else { return false };
        let label = label.trim_start_matches('@');
        let own = t.parent(lambda).filter(|p| t.kind(*p) == LABELED_EXPRESSION).and_then(|l| t.children(l).find(|c| t.kind(*c) == LABEL_QUALIFIER)).map(|q| t.node_text(q).trim_end_matches('@').to_owned());
        let call_name = t
            .parent(lambda)
            .filter(|p| matches!(t.kind(*p), VALUE_ARGUMENT | LAMBDA_ARGUMENT))
            .and_then(|a| t.strict_parent_of_kinds(a, &[CALL_EXPRESSION]))
            .and_then(|c| t.callee_expression(c))
            .map(|c| t.node_text(c).to_owned());
        return own.as_deref() == Some(label) || (own.is_none() && call_name.as_deref() == Some(label));
    }
    let last = t.function_literal(lambda).and_then(|f| t.first_child_of_kind(f, BLOCK)).and_then(|b| t.children(b).filter(|c| !t.kind(*c).is_token()).last());
    last == Some(statement)
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/IgnoredReturnValueSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_and_the_return_is_ignored, "", r#"fun foo() {
    listOf("hello")
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_before_a_valid_return, "", r#"fun foo() : Int {
    listOf("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_in_chain_and_the_return_is_ignored, "", r#"fun foo() {
    listOf("hello").isEmpty().not()
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_before_a_semicolon, "", r#"fun foo() {
    listOf("hello");println("foo")
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_after_a_semicolon, "", r#"fun foo() {
    println("foo");listOf("hello")
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_between_comments, "", r#"fun foo() {
    listOf("hello")//foo
}"#, 0);
    typed_case!(does_not_report_when_an_extension_function_which_returns_a_value_is_called_and_the_return_is_ignored, "", r#"fun Int.isTheAnswer(): Boolean = this == 42
fun foo(input: Int) {
    input.isTheAnswer()
}"#, 0);
    typed_case!(does_not_report_when_the_return_value_is_assigned_to_a_pre_existing_variable, "", r#"package test

annotation class CheckReturnValue

@CheckReturnValue
@Deprecated("Yes")
fun listA() = listOf("hello")

fun foo() {
    var x: List<String>
    x = listA()
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_doesn_t_return_a_value_is_called, "", r#"fun noReturnValue() {}

fun foo() {
    noReturnValue()
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_in_a_test_statement, "", r#"fun returnsBoolean() = true

fun f() {
    if (returnsBoolean()) {}
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_in_a_comparison, "", r#"fun returnsInt() = 42

fun f() {
    if (42 == returnsInt()) {}
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_as_parameter_for_another_call, "", r#"fun returnsInt() = 42

fun f() {
    println(returnsInt())
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_with_named_parameters, "", r#"fun returnsInt() = 42

fun f() {
    println(message = returnsInt())
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_assigned_to_set, "", r#"fun returnsInt() = 42

fun f() {
    val map = mutableMapOf<String, Int>()
    map["some-key"] = returnsInt()
    map.put("another-key", returnsInt())
}"#, 0);
    #[test]
    fn reports_when_a_function_which_returns_a_value_is_called_and_the_return_is_ignored() {
        use crate::rules::detekt::test_util::{lint_typed_files, messages, trim_indent};
        let code = trim_indent("package annotation\n\n@CheckReturnValue\nfun listOfChecked(value: String) = listOf(value)\n\nfun foo() {\n    listOfChecked(\"hello\")\n    println(\"foo\")\n}");
        let annotation = "package annotation\n\nannotation class CheckReturnValue";
        let Some(issues) = lint_typed_files(super::provider(), "", &code, &[annotation]) else { return };
        assert_eq!(messages(&issues), vec!["The call listOfChecked is returning a value that is ignored."]);
    }
    typed_messages!(reports_when_a_function_which_returns_a_value_is_called_before_a_valid_return, "", r#"package noreturn

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_case!(reports_when_a_function_which_returns_a_value_is_called_in_chain_as_first_statement_and_the_return_is_ignored, "", r#"package noreturn

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello").isEmpty().not()
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_returns_a_value_is_called_in_the_middle_of_a_chain_and_the_return_is_ignored, "", r#"package noreturn

annotation class CheckReturnValue

@CheckReturnValue
fun String.listOfChecked() = listOf(this)

fun foo() : Int {
    val hello = "world "
    hello.uppercase()
        .trim()
        .listOfChecked()
        .isEmpty()
        .not()
    return 42
}"#, 0);
    typed_messages!(reports_when_a_function_which_returns_a_value_is_called_in_the_end_of_a_chain_and_the_return_is_ignored, "", r#"package noreturn

annotation class CheckReturnValue

@CheckReturnValue
fun String.listOfChecked() = listOf(this)

fun foo() : Int {
    val hello = "world "
    hello.uppercase()
        .trim()
        .listOfChecked()
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_messages!(reports_when_a_function_which_returns_a_value_is_called_before_a_semicolon, "", r#"package special

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() {
    listOfChecked("hello");println("foo")
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_messages!(reports_when_a_function_which_returns_a_value_is_called_after_a_semicolon, "", r#"package special

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    println("foo");listOfChecked("hello")
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_messages!(reports_when_a_function_which_returns_a_value_is_called_between_comments, "", r#"package special

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    /* foo */listOfChecked("hello")//foo
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_messages!(reports_when_an_extension_function_which_returns_a_value_is_called_and_the_return_is_ignored, "", r#"package specialize

annotation class CheckReturnValue

@CheckReturnValue
fun Int.isTheAnswer(): Boolean = this == 42
fun foo(input: Int) : Int {
    input.isTheAnswer()
    return 42
}"#, ["The call isTheAnswer is returning a value that is ignored."]);
    typed_case!(does_not_report_when_the_return_value_is_assigned_to_a_pre_existing_variable_2, "", r#"package specialize

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    var x: List<String>
    x = listOfChecked("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_which_doesn_t_return_a_value_is_called_2, "", r#"package specialize

annotation class CheckReturnValue

@CheckReturnValue
fun noReturnValue() {}

fun foo() : Int {
    noReturnValue()
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_in_a_test_statement_2, "", r#"package comparison

annotation class CheckReturnValue

@CheckReturnValue
fun returnsBoolean() = true

fun f() {
    if (returnsBoolean()) {}
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_in_a_comparison_2, "", r#"package comparison

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun f() {
    if (42 == returnsInt()) {}
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_as_parameter_for_another_call_2, "", r#"package parameter

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun f() {
    println(returnsInt())
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_used_with_named_parameters_2, "", r#"package parameter

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun f() {
    println(message = returnsInt())
}"#, 0);
    typed_case!(does_not_report_when_a_function_is_the_last_statement_in_a_block_and_it_s_used, "", r#"package block

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

val result = if (true) {
    1
} else {
    returnsInt()
}"#, 0);
    typed_case!(report_when_a_function_is_not_the_last_statement_in_a_if_block_and_if_block_is_used, "", r#"package block

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

val result = if (true) {
    1
} else {
    returnsInt()
    2
}"#, 1);
    typed_case!(does_not_report_when_a_function_is_the_last_statement_in_a_block_and_it_s_in_a_chain, "", r#"package block

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun test() {
    if (true) {
        1
    } else {
        returnsInt()
    }.plus(1)
}"#, 0);
    typed_case!(report_when_a_function_is_not_the_last_statement_in_a_block_and_it_s_in_a_chain, "", r#"package block

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun test() {
    if (true) {
        1
    } else {
        returnsInt()
        2
    }.plus(1)
}"#, 1);
    typed_case!(report_when_a_function_is_the_last_statement_in_a_block, "", r#"package block

annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun test() {
    if (true) {
        println("hello")
    } else {
        returnsInt()
    }
}"#, 1);
    typed_case!(does_not_report_when_a_function_return_value_is_consumed_in_a_chain_that_returns_a_unit, "", r#"package callchain

annotation class CheckReturnValue

@CheckReturnValue
fun String.listOfChecked() = listOf(this)
fun List<String>.print() { println(this) }

fun foo() : Int {
    val hello = "world "
    hello.uppercase()
        .trim()
        .listOfChecked()
        .print()
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_s_return_value_is_assigned_to_set_2, "", r#"annotation class CheckReturnValue

@CheckReturnValue
fun returnsInt() = 42

fun f() {
    val map = mutableMapOf<String, Int>()
    map["some-key"] = returnsInt()
    map.put("another-key", returnsInt())
}"#, 0);
    typed_case!(reports_when_the_containing_class_of_a_function_has_checkreturnvalue, "", r#"package foo

annotation class CheckReturnValue

@CheckReturnValue
class Assertions {
    fun listOfChecked(value: String) = listOf(value)
}

fun main() {
    Assertions().listOfChecked("hello")
}"#, 1);
    typed_case!(reports_when_the_containing_object_of_a_function_has_checkreturnvalue, "", r#"package foo

annotation class CheckReturnValue

@CheckReturnValue
object Assertions {
    fun listOfChecked(value: String) = listOf(value)
}

fun main() {
    Assertions.listOfChecked("hello")
}"#, 1);
    typed_case!(does_not_report_when_the_containing_class_of_a_function_has_checkreturnvalue_but_the_function_has_canignorereturnvalue, "", r#"package foo

annotation class CheckReturnValue
annotation class CanIgnoreReturnValue

@CheckReturnValue
class Assertions {
    @CanIgnoreReturnValue
    fun listOfChecked(value: String) = listOf(value)
}

fun main() {
    Assertions().listOfChecked("hello")
}"#, 0);
    typed_case!(does_not_report_when_the_containing_class_of_a_function_has_no_checkreturnvalue_but_the_parent_class_has_checkreturnvalue, "", r#"package foo

annotation class CheckReturnValue

@CheckReturnValue
class Parent {
    class Child {
        fun listOfChecked(value: String) = listOf(value)
    }
}

fun main() {
    Parent.Child().listOfChecked("hello")
}"#, 0);
    typed_case!(reports_ignored_return_value_in_lambda_of_with_function, "", r#"fun test(db: Database, sql: String) {
    with(db) {
        insert(sql) // Should be detected
    }
    with(db) {
        return@with insert(sql) // Should be detected
    }

    with(db) { insert(sql).execute() }
    with(db) { foo(insert(sql)) }
    with(db) { insert(sql) }.execute()
    val x = with(db) { insert(sql) }
}

annotation class CheckResult

class Database {
    @CheckResult
    fun insert(query: String): Insert = TODO()
}

class Insert {
    fun execute(): Int = TODO()
}

fun foo(insert: Insert) {}"#, 2);
    typed_case!(reports_ignored_return_value_in_lambda_of_run_function, "", r#"fun test(db: Database, sql: String) {
    db.run {
        insert(sql) // Should be detected
    }
}

annotation class CheckResult

class Database {
    @CheckResult
    fun insert(query: String): Insert = TODO()
}

class Insert {
    fun execute(): Int = TODO()
}"#, 1);
    typed_case!(reports_ignored_return_value_in_lambda_of_let_function, "", r#"fun test(db: Database, sql: String) {
    db.let {
        it.insert(sql) // Should be detected
    }
}

annotation class CheckResult

class Database {
    @CheckResult
    fun insert(query: String): Insert = TODO()
}

class Insert {
    fun execute(): Int = TODO()
}"#, 1);
    typed_messages!(reports_when_a_function_is_annotated_with_the_custom_annotation, "returnValueAnnotations: ['*.CustomReturn']", r#"package config
annotation class CustomReturn

@CustomReturn
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_case!(does_not_report_when_a_function_is_annotated_with_the_not_included_annotation, "returnValueAnnotations: ['*.CustomReturn']", r#"package config

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_is_not_annotated, "returnValueAnnotations: ['*.CustomReturn']", r#"package config

fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, 0);
    typed_messages!(reports_when_a_function_is_annotated_with_a_custom_annotation, "restrictToConfig: false", r#"package config

annotation class CheckReturnValue

@CheckReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_messages!(reports_when_a_function_is_not_annotated, "restrictToConfig: false", r#"fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, ["The call listOfChecked is returning a value that is ignored."]);
    typed_messages!(reports_when_a_single_function_inside_main_is_not_annotated_5806, "restrictToConfig: false", r#"fun main() {
    ignoredReturn()
}

fun ignoredReturn(): String = "asd""#, ["The call ignoredReturn is returning a value that is ignored."]);
    typed_messages!(reports_when_a_function_returns_type_that_should_not_be_ignored, "restrictToConfig: false", r#"import kotlinx.coroutines.flow.MutableStateFlow

fun flowOfChecked(value: String) = MutableStateFlow(value)

fun foo() : Int {
    flowOfChecked("hello")
    return 42
}"#, ["The call flowOfChecked is returning a value that is ignored."]);
    typed_case!(does_not_report_when_a_function_has_canignorereturnvalue, "restrictToConfig: false", r#"package foo

annotation class CanIgnoreReturnValue

@CanIgnoreReturnValue
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_has_a_custom_annotation, "ignoreReturnValueAnnotations: ['*.CustomIgnoreReturn']\nrestrictToConfig: false", r#"package foo

annotation class CustomIgnoreReturn

@CustomIgnoreReturn
fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_has_a_custom_annotation_on_parent, "ignoreReturnValueAnnotations: ['*.CustomIgnoreReturn']\nrestrictToConfig: false", r#"package foo

annotation class CustomIgnoreReturn

@CustomIgnoreReturn
object Foo {
    fun listOfChecked(value: String) = listOf(value)
}

fun foo() : Int {
    Foo.listOfChecked("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_is_in_ignorefunctioncall, "ignoreFunctionCall: ['foo.listOfChecked']\nrestrictToConfig: false", r#"package foo

fun listOfChecked(value: String) = listOf(value)

fun foo() : Int {
    listOfChecked("hello")
    return 42
}"#, 0);
    typed_case!(does_not_report_when_a_function_returns_unit, "restrictToConfig: false", r#"fun foo() {
    println(42)
}"#, 0);
    typed_case!(does_not_report_when_an_anonymous_function_returns_unit, "restrictToConfig: false", r#"fun foo(bar: (Int) -> Unit) {
    bar(42)
}"#, 0);
    typed_case!(does_not_report_when_a_function_returns_nothing, "restrictToConfig: false", r#"fun foo() {
    TODO("tbd")
}"#, 0);
    typed_case!(does_not_report_when_an_anonymous_function_returns_nothing, "restrictToConfig: false", r#"fun foo() {
    val bar: (String) -> Nothing = {
        TODO("tbd")
    }
    bar("Hello")
}"#, 0);
    typed_messages!(reports_when_result_of_function_returning_flow_is_ignored, "", r#"import kotlinx.coroutines.flow.flowOf

fun foo() {
    flowOf(1, 2, 3)
}"#, ["The call flowOf is returning a value that is ignored."]);
    typed_messages!(reports_when_a_function_returned_result_is_used_in_a_chain_that_returns_a_flow, "", r#"import kotlinx.coroutines.flow.*

fun foo() {
    flowOf(1, 2, 3)
        .onEach { println(it) }
}"#, ["The call onEach is returning a value that is ignored."]);
    typed_case!(does_not_report_when_a_function_returned_value_is_used_to_be_returned, "", r#"import kotlinx.coroutines.flow.flowOf

fun foo() = flowOf(1, 2, 3)"#, 0);
    typed_case!(does_not_report_when_a_function_returned_value_is_consumed_in_a_chain_that_returns_an_unit, "", r#"import kotlinx.coroutines.flow.*

suspend fun foo() {
    flowOf(1, 2, 3)
        .onEach { println(it) }
        .collect()
}"#, 0);
    typed_messages!(reports_when_result_of_function_returning_lambda_is_ignored, "", r#"fun returnsALambda(): () -> Int = {
    42
}

fun foo() : Int {
    returnsALambda()
    return 42
}"#, ["The call returnsALambda is returning a value that is ignored."]);
    typed_messages!(reports_when_result_of_function_returning_lambda_with_arguments_is_ignored, "", r#"fun returnsALambda(): (Boolean, String) -> Int = { _, _ ->
    42
}

fun foo() : Int {
    returnsALambda()
    return 42
}"#, ["The call returnsALambda is returning a value that is ignored."]);
    typed_case!(doesn_t_report_when_result_of_function_returning_lambda_is_ignored, "", r#"fun returnsALambda(): () -> Int = {
    42
}

fun foo() : Int {
    returnsALambda().invoke()
    return 42
}"#, 0);
    typed_case_ignored!("test needs detekt's Java test sources (com.example.ignore_return_value); the test harness has no Java source modules", reports_when_annotation_is_on_the_method, "", r#"import com.example.ignore_return_value.Foo

fun test(foo: Foo) {
    foo.foo()
}"#, 1);
    typed_case_ignored!("test needs detekt's Java test sources (com.example.ignore_return_value); the test harness has no Java source modules", reports_when_annotation_is_on_the_package, "", r#"import com.example.ignore_return_value.annotation_on_package.Bar

fun test(bar: Bar) {
    bar.bar()
}"#, 1);
    typed_case_ignored!("test needs detekt's Java test sources (com.example.ignore_return_value); the test harness has no Java source modules", does_not_report_when_a_function_s_return_value_is_assigned_to_set_2_2, "", r#"import com.example.ignore_return_value.Foo

fun test(foo: Foo) {
    val map = mutableMapOf<String, Any>()
    map["some_key"] = foo.foo()
    map.put("another-key", foo.foo())
}"#, 0);

}
