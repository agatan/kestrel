//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnusedVariable.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use std::collections::BTreeMap;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::NodeId;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "UnusedVariable", rule_set: "style", description: "Variable is unused and should be removed.", active_by_default: true, requires_types: true, autocorrect: false },
        create: |meta, config: &Config| {
            let allowed = config.str_or("allowedNames", "ignored|_");
            let allowed_names = crate::rules::detekt::common::JavaRegex::new(&allowed).unwrap_or_else(|e| crate::rules::detekt::common::invalid_config(meta, "allowedNames", e));
            Box::new(UnusedVariable { meta: meta.clone(), allowed_names })
        },
    }
}

struct UnusedVariable {
    meta: RuleMeta,
    allowed_names: crate::rules::detekt::common::JavaRegex,
}

impl Rule for UnusedVariable {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        // Declarations by node (in source order).
        let mut variables: BTreeMap<NodeId, ()> = BTreeMap::new();
        for &p in ctx.nodes(PROPERTY) {
            if t.is_local(p) {
                variables.insert(p, ());
            }
        }
        for &e in ctx.nodes(DESTRUCTURING_DECLARATION_ENTRY) {
            variables.insert(e, ());
        }
        for &p in ctx.nodes(VALUE_PARAMETER) {
            // Destructured lambda parameters register their entries (above); loop variables.
            if t.parent(p).is_some_and(|f| t.kind(f) == FOR) && t.first_child_of_kind(p, DESTRUCTURING_DECLARATION).is_none() {
                variables.insert(p, ());
            }
        }
        let mut used = std::collections::HashSet::new();
        for &r in ctx.nodes(REFERENCE_EXPRESSION) {
            // `mainReference.resolveToSymbol() as? KaVariableSymbol` and its declaration.
            if let Some(s) = sem.reference(r).filter(|s| s.kind().is_variable()) {
                if let Some(d) = s.declaration_node() {
                    used.insert(d);
                }
            }
        }
        for (v, _) in variables {
            if used.contains(&v) {
                continue;
            }
            let name = t.name(v).unwrap_or("<no name provided>");
            if self.allowed_names.matches(name) {
                continue;
            }
            // `Entity.atName`.
            match t.name_identifier(v) {
                Some(n) => {
                    let r = t.node(n);
                    ctx.report_range(v, r.start, r.end, format!("Variable `{name}` is unused."));
                }
                None => ctx.report(v, format!("Variable `{name}` is unused.")),
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnusedVariableSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(local_in_function_of_anonymous_object_property, "", r#"class C {
    private val policy = object {
        fun f(x: Int) {
            val a = x
            println(a)
        }
    }
    fun g() = policy.f(1)
}"#, 0);
    typed_case!(does_not_report_local_function_variable_used_by_implicit_invoke, "", r#"
        fun <T, R> apply(f: (R) -> T, value: R): T {
            val local: (R) -> T = f
            return local(value)
        }
    "#, 0);
    typed_case!(does_not_report_local_callable_reference_used_by_implicit_invoke, "", r#"
        fun elapsed(): Long {
            val now: () -> Long = System::nanoTime
            return now() - 1
        }
    "#, 0);
    typed_messages!(reports_only_local_function_variable_not_used_by_implicit_invoke, "", r#"
        fun apply(f: () -> Int): Int {
            val used: () -> Int = f
            val unused: () -> Int = f
            return used()
        }
    "#, ["Variable `unused` is unused."]);

    typed_case!(not_report_ignored_variables_in_function_scope, "", r#"fun test() {
    val _ = 1 // ignored
    val foo = 2 // not ignored
    val ignored = 3 // ignored   
}"#, 1);
    typed_messages!(are_specific_for_local_variables, "", r#"fun foo() { val unused = 1 }"#, ["Variable `unused` is unused."]);
    typed_case!(reports_unused_variables_in_top_level_functions, "", r#"fun foo() {
    val a = 12
    val b = 32
    println(a)
}"#, 1);
    typed_starts!(reports_when_variable_has_same_name_as_function_parameter, "", r#"fun foo(a:Int) {
    println(a)
    val a = 12
    val b = 12
}"#, [(3, 9), (4, 9)]);
    typed_case!(should_not_report_unused_function_parameters, "", r#"fun foo(bar:Int) { }"#, 0);
    typed_case!(reports_unused_local_variables, "", r#"class Test {
    private val used = "This is used"                
    fun use() {
        val unused = used
        println(used)
    }
}"#, 1);
    typed_case!(reports_unused_local_variables_when_they_have_same_name_as_parameter, "", r#"class Test {
  private val foo = "member"

  fun usingMember() {
      val foo = "non-member" // not used
      println(this.foo)
  }

  fun usingLocal() {
        val foo = "non-member" // used
        println(foo)
  }
}"#, 1);
    typed_case!(
        does_not_report_when_variable_is_used_in_dot_call,
        "",
        "fun main() {\n    val variable = \"used variable\"\n    val consumer = Function1<String, String> { it }\n    consumer.apply(variable)\n}",
        0
    );
    typed_case!(should_not_report_used_loop_parameter, "", r#"fun use() {
    for (i in 0 until 10) {
        println(i)
    }
}"#, 0);
    typed_case!(reports_unused_loop_parameter, "", r#"fun use() {
  for (i in 0 until 10) { }
}"#, 1);
    typed_case!(reports_unused_loop_property_in_indexed_array, "", r#"fun use() {
    val array = intArrayOf(1, 2, 3)
    for ((index, value) in array.withIndex()) {
        println(index)
    }
}"#, 1);
    typed_case!(reports_all_unused_loop_parameters_in_indexed_array, "", r#"fun use() {
    val array = intArrayOf(1, 2, 3)
    for ((index, value) in array.withIndex()) {
    }
}"#, 2);
    typed_case!(does_not_report_used_loop_parameters_in_indexed_array, "", r#"fun use() {
    val array = intArrayOf(1, 2, 3)
    for ((index, value) in array.withIndex()) {
        println(index)
        println(value)
    }
}"#, 0);
    typed_case!(
        does_not_report_when_used_in_when_guard_clause,
        "",
        "fun main() {\n    val a = '1'.digitToInt() + 1\n    val b = true // false positive UnusedVariable on `b`\n    val c = false\n    when (a) {\n        1 if b -> Unit\n        2 -> if (c) Unit else Unit\n    }\n}",
        0
    );

    typed_case!(does_report_unused_variables_with_keyword_name, "", r#"fun main() {
    val `in` = "foo"
}"#, 1);
    typed_case!(does_not_report_used_variables_with_keyword_name, "", r#"fun main() {
    val `in` = "fee"
    val expected = "foo"
    println(expected == `in`)
}"#, 0);
    typed_case!(does_not_report_used_variables_when_referenced_with_backticks, "", r#"fun main() {
    val actual = "fee"
    val expected = "foo"
    println(expected == `actual`)
}"#, 0);
    typed_case!(does_not_report_used_variables_when_declared_with_backticks, "", r#"fun main() {
    val `actual` = "fee"
    val expected = "foo"
    println(expected == actual)
}"#, 0);
    typed_case!(package_declarations_are_ignored, "", r#"package org.detekt
fun main() {
    val org = 1
    val detekt = 1
    println("foo")
}"#, 2);
    typed_case!(import_declarations_are_ignored, "", r#"import org.detekt.Foo
fun main() {
    val org = 1
    val detekt = 1
    println("foo")
}"#, 2);
    typed_case!(reports_unused_variable_in_lambda, "", r#"val function = Function1<Unit, Unit> {
    val used = "used"
    val unused = "unused"
    println(used)
}"#, 1);
    typed_case!(reports_unused_variable_in_lambda_with_return, "", r#"val function = Function1<Unit, String> {
    val used = "used"
    val unused = "unused"
    used
}"#, 1);
    typed_case!(correctly_reports_the_unused_structured_variable, "", r#"fun main(){
    val (used, unused) = 1 to 2
    println(used)
}"#, 1);
    typed_case!(does_not_report_used_destructured_lambda_parameters_issue_8942, "", r#"fun main() {
    val pairs = listOf(1 to "one", 2 to "two")
    pairs.forEach { (number, text) ->
        println(number)
        println(text)
    }
}"#, 0);
    typed_messages!(reports_unused_destructured_lambda_parameters, "", r#"fun main() {
    val pairs = listOf(1 to "one", 2 to "two")
    pairs.forEach { (number, text) ->
        println(number)
    }
}"#, ["Variable `text` is unused."]);
    typed_case_ignored!("resolver gap: the receiver of an implicit invoke inside a nested lambda keeps an uncompleted candidate reference (WithCandidate)", does_not_report_used_destructured_lambda_parameters_in_nested_scope, "", r#"typealias Predicate = (Any) -> Boolean
typealias Block = (Any) -> Unit

fun main() {
    val dependencies = listOf<Pair<Predicate, Block>>(
        { it: Any -> it is String } to { it: Any -> println(it) }
    )
    dependencies.forEach { (predicate, block) ->
        if (predicate("test")) {
            block("result")
        }
    }
}"#, 0);

}
