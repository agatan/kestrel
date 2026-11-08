//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnusedPrivateFunction.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use std::collections::BTreeMap;

use ktrs_semantic::{Semantic, SymbolHandle};
use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "UnusedPrivateFunction", rule_set: "style", description: "Private function is unused and should be removed.", active_by_default: true, requires_types: true, autocorrect: false },
        create: |meta, config: &Config| {
            let allowed = config.str_or("allowedNames", "");
            let allowed_names = JavaRegex::new(&allowed).unwrap_or_else(|e| crate::rules::detekt::common::invalid_config(meta, "allowedNames", e));
            Box::new(UnusedPrivateFunction { meta: meta.clone(), allowed_names })
        },
    }
}

struct UnusedPrivateFunction {
    meta: RuleMeta,
    allowed_names: JavaRegex,
}

/// `OperatorConventions.getOperationSymbolForName`: the operator tokens a convention name is
/// used through (the comparison and equality names map to all their tokens).
fn operator_tokens(name: &str) -> &'static [&'static str] {
    match name {
        "inc" => &["++"],
        "dec" => &["--"],
        "unaryPlus" | "plus" => &["+"],
        "unaryMinus" | "minus" => &["-"],
        "not" => &["!"],
        "times" => &["*"],
        "div" => &["/"],
        "rem" => &["%"],
        "rangeTo" => &[".."],
        "rangeUntil" => &["..<"],
        "timesAssign" => &["*="],
        "divAssign" => &["/="],
        "remAssign" => &["%="],
        "plusAssign" => &["+="],
        "minusAssign" => &["-="],
        "compareTo" => &["<", ">", "<=", ">="],
        "equals" => &["==", "!="],
        _ => &[],
    }
}

impl Rule for UnusedPrivateFunction {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut declarations: BTreeMap<String, Vec<NodeId>> = BTreeMap::new();
        for &f in ctx.nodes(FUN) {
            let in_interface = t.strict_parent_of_kinds(f, &[CLASS]).is_some_and(|c| t.is_interface(c));
            if in_interface || !t.is_private(f) {
                continue;
            }
            let name = t.name(f).unwrap_or("<no name provided>");
            if !self.allowed_names.matches(name) {
                declarations.entry(name.to_owned()).or_default().push(f);
            }
        }
        if declarations.is_empty() {
            return;
        }
        // References by name; calls of operator functions declared in the file by symbol.
        let mut references: BTreeMap<String, Vec<NodeId>> = BTreeMap::new();
        let mut invoke_references: Vec<(SymbolHandle, NodeId)> = Vec::new();
        for &r in ctx.nodes(REFERENCE_EXPRESSION) {
            references.entry(t.node_text(r).trim_matches('`').to_owned()).or_default().push(r);
        }
        for &r in ctx.nodes(OPERATION_REFERENCE) {
            references.entry(t.node_text(r).to_owned()).or_default().push(r);
        }
        for &r in ctx.nodes(ARRAY_ACCESS_EXPRESSION) {
            references.entry("get".to_owned()).or_default().push(r);
        }
        for &c in ctx.nodes(CALL_EXPRESSION) {
            if let Some(s) = sem.call(c).filter(|x| x.kind() == ktrs_semantic::CallKind::Function).map(|x| x.symbol()) {
                if s.declaration_node().is_some_and(|d| t.kind(d) == FUN && t.has_modifier(d, OPERATOR_KEYWORD)) {
                    invoke_references.push((s.handle, c));
                }
            }
        }
        let has_property_delegates = !ctx.nodes(PROPERTY_DELEGATE).is_empty();
        let mut found = Vec::new();
        for (name, functions) in &declarations {
            let is_operator = functions.iter().any(|f| t.has_modifier(*f, OPERATOR_KEYWORD));
            let refs = references.get(name).cloned().unwrap_or_default();
            let unused: Vec<NodeId> = if functions.len() > 1 || is_operator {
                if is_operator && matches!(name.as_str(), "getValue" | "setValue" | "provideDelegate") && has_property_delegates {
                    // The delegate's accessor calls have no source in the semantic model, so
                    // their use cannot be told apart; these functions are not reported.
                    Vec::new()
                } else {
                    let mut via_operator: Vec<NodeId> = Vec::new();
                    if is_operator && name != "invoke" {
                        for token in operator_tokens(name) {
                            via_operator.extend(references.get(*token).cloned().unwrap_or_default());
                        }
                        if matches!(name.as_str(), "plus" | "minus" | "times" | "div" | "rem") {
                            for token in operator_tokens(name) {
                                via_operator.extend(references.get(&format!("{token}=")).cloned().unwrap_or_default());
                            }
                        }
                        if name == "contains" {
                            via_operator.extend(references.get("in").cloned().unwrap_or_default());
                            via_operator.extend(references.get("!in").cloned().unwrap_or_default());
                        }
                    } else if name == "invoke" {
                        for f in functions {
                            if let Some(s) = sem.declaration(*f) {
                                via_operator.extend(invoke_references.iter().filter(|(h, _)| *h == s.handle).map(|(_, c)| *c));
                            }
                        }
                    }
                    let referenced: Vec<NodeId> = refs
                        .iter()
                        .chain(&via_operator)
                        .filter_map(|r| referenced_function(sem, *r))
                        .collect();
                    functions.iter().copied().filter(|f| !referenced.contains(f)).collect()
                }
            } else if refs.is_empty() {
                functions.clone()
            } else {
                Vec::new()
            };
            for f in unused {
                found.push((f, format!("Private function `{name}` is unused.")));
            }
        }
        found.sort();
        for (f, m) in found {
            match t.name_identifier(f) {
                Some(n) => {
                    let r = t.node(n);
                    ctx.report_range(f, r.start, r.end, m);
                }
                None => ctx.report(f, m),
            }
        }
    }
}

/// The declaration of the function a reference resolves to.
fn referenced_function(sem: Semantic<'_>, r: NodeId) -> Option<NodeId> {
    let symbol = sem.call(r).filter(|c| c.kind() == ktrs_semantic::CallKind::Function).map(|c| c.symbol()).or_else(|| sem.reference(r).filter(|s| s.kind() == ktrs_semantic::SymbolKind::Function))?;
    symbol.declaration_node()
}


// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnusedPrivateFunctionSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_private_invoke_operator_called_through_local_variable, "", r#"
        class Callable {
            private operator fun invoke(value: Int): Int = value

            fun call(): Int {
                val callable = this
                return callable(1)
            }
        }
    "#, 0);
    typed_messages!(reports_only_private_invoke_overload_not_called_through_local_variable, "", r#"
        class Callable {
            private operator fun invoke(value: Int): Int = value
            private operator fun invoke(value: String): String = value

            fun call(): Int {
                val callable = this
                return callable(1)
            }
        }
    "#, ["Private function `invoke` is unused."]);

    typed_case!(should_not_report_parameters_in_interface_functions, "", r#"interface UserPlugin {
    fun plug(application: Application)
    fun unplug()
}"#, 0);
    typed_case!(should_not_report_parameters_in_expect_class_functions, "", r#"expect class Foo {
    fun bar(i: Int)
    fun baz(i: Int, s: String)
}"#, 0);
    typed_case!(should_not_report_parameters_in_expect_object_functions, "", r#"expect object Foo {
    fun bar(i: Int)
    fun baz(i: Int, s: String)
}"#, 0);
    typed_case!(should_not_report_parameters_in_expect_functions, "", r#"expect fun bar(i: Int)
expect fun baz(i: Int, s: String)"#, 0);
    typed_case!(should_not_report_parameters_in_expect_class_with_constructor, "", r#"expect class Foo1(private val bar: String) {}
expect class Foo2(bar: String) {}"#, 0);
    typed_case!(should_not_report_parameters_in_external_functions, "", r#"external fun foo(bar: String)"#, 0);
    typed_case!(should_not_report_functions_in_external_classes, "", r#"external class Bugsnag {
    companion object {
        fun start(value: Int)
        fun notify(error: String)
    }
}"#, 0);
    typed_case!(should_not_report_parameters_in_protected_functions, "", r#"open class Foo {
    protected fun fee(bar: String) {}
}"#, 0);
    typed_case!(should_not_report_parameters_in_not_private_functions, "", r#"override fun funA() {
    objectA.resolve(valA, object : MyCallback {
        override fun onResolveFailed(throwable: Throwable) {
            errorMessage.visibility = View.VISIBLE
        }
    })
}"#, 0);
    typed_case!(should_not_report_in_overridden_classes, "", r#"abstract class Parent {
    abstract fun abstractFun(arg: Any)
    open fun openFun(arg: Any): Int = 0
}

class Child : Parent() {
    override fun abstractFun(arg: Any) {
        println(arg)
    }

    override fun openFun(arg: Any): Int {
        println(arg)
        return 1
    }
}"#, 0);
    typed_case!(should_not_report_internal_classes, "", r#"internal class IC // unused but internal"#, 0);
    typed_case!(should_not_report_used_constants, "", r#"class A {
    companion object {
        private const val MY_CONST = 42
    }

    fun a() {
        println("My const = " + MY_CONST.toLong())
    }
}"#, 0);
    typed_case!(reports_top_level_unused_functions, "", r#"private fun unusedTopLevelFunction() = 5"#, 1);
    typed_case!(does_not_report_used_top_level_functions, "", r#"private fun calledFromMain() {}

fun main(args: Array<String>) {
    calledFromMain()
}"#, 0);
    typed_case!(does_not_report_used_private_functions, "", r#"class Test {
    val value = usedMethod()

    private fun usedMethod(): Int {
        return 5
    }
}"#, 0);
    typed_case!(reports_unused_private_functions, "", r#"class Test {
    private fun unusedFunction(): Int {
        return 5
    }
}"#, 1);
    typed_case!(does_not_report_function_used_in_interface_1613, "", r#"interface Bar {
    fun doSomething() {
        doSomethingElse()
    }
}
private fun doSomethingElse() {}"#, 0);
    typed_case!(reports_the_non_called_private_function, "", r#"class Test {
    private fun unusedFunction() {
        return someOtherUnusedFunction()
    }

    private fun someOtherUnusedFunction() {
        println("Never used")
    }
}"#, 1);
    typed_messages!(are_specific_for_private_functions, "", r#"class Test {
    private fun unusedFunction(): Int {
        return 5
    }
}"#, ["Private function `unusedFunction` is unused."]);
    typed_case!(does_not_report_annotated_private_functions, "", r#"@Suppress("UnusedPrivateFunction")
private fun foo(): String = """#, 0);
    typed_messages!(reports_private_functions_without_annotation, "", r#"private fun foo(): String = """#, ["Private function `foo` is unused."]);
    typed_case!(does_not_report_private_functions_in_annotated_class, "", r#"@Suppress("UnusedPrivateFunction")
class Test {
    private fun foo(): String = ""
}"#, 0);
    typed_case!(does_not_report_private_functions_in_class_with_annotated_outer_class, "", r#"@Suppress("UnusedPrivateFunction")
class Test {
    private fun foo(): String = ""
    private fun bar(): String = ""

    class InnerTest {
        private fun baz(): String = ""
    }
}"#, 0);
    typed_case!(does_not_report_used_plus_operator_1354, "", r#"import java.util.Date
class Foo {
    val bla: Date = Date(System.currentTimeMillis()) + 300L
    companion object {
        private operator fun Date.plus(diff: Long): Date = Date(this.time + diff)
    }
}"#, 0);
    typed_case!(does_not_report_when_invoke_operator_is_used_4435, "", r#"object Test {
    private operator fun invoke(i: Int): Int = i

    fun answer() = Test(1)
}

val answer = Test.answer()"#, 0);
    typed_case!(does_not_report_used_invoke_operator_defined_in_companion, "", r#"class A {
    companion object {
        private operator fun invoke(i: Int): Int = i
    }
    val answer = A(1)
}"#, 0);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_not_report_used_invoke_operator_in_file_with_instance, "", r#"class A
private operator fun A.invoke(i: Int): Int = i
fun answer() = A()(9)
val answer = answer()"#, 0);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_not_report_used_nullable_dispatch_receiver_invoke_operator_in_file, "", r#"class A
private operator fun A?.invoke(i: Int): Int = i
fun answer() = A()(9)
val answer = answer()"#, 0);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_not_report_used_invoke_operator_is_used_with_child_class_dispatcher, "", r#"open class A
class B : A()
private operator fun A.invoke(i: Int): Int = i
val answer = B()(1)"#, 0);
    typed_case!(does_report_unused_overloaded_invoke_operator, "", r#"open class A {
    companion object {
        private operator fun invoke(i: Int): Int = i
        private operator fun invoke(i: Int, j: Int): Int = i
    }
    val answer = A(1, 1)
}"#, 1);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_report_unused_overloaded_invoke_operator_with_nullable_int, "", r#"class A
private operator fun A.invoke(i: Int): Int = i
private operator fun A.invoke(i: Int?): Int = i ?: 0
fun answer() = A()(9)
val answer = answer()"#, 1);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_report_unused_overloaded_invoke_operator_with_non_null_int, "", r#"class A
private operator fun A.invoke(i: Int): Int = i
private operator fun A.invoke(i: Int?): Int = i ?: 0
val nullableInt: Int? = if (System.currentTimeMillis() % 2 == 0L) 0 else null
fun answer() = A()(nullableInt)
val answer = answer()"#, 1);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_not_report_used_invoke_operator_when_both_dispatch_and_extension_is_present, "", r#"class A
class B {
    private operator fun A.invoke(i: Int): Int = i
    val answer = A()(1)
}"#, 0);
    typed_case_ignored!("resolver gap: the implicit invoke of an extension `invoke` operator resolves with an error (ResolvedError)", does_not_report_used_invoke_operator_in_companion_when_both_dispatch_and_extension_is_present, "", r#"class A
class B {
    companion object {
        private operator fun A.invoke(i: Int): Int = i
    }
    val answer = A()(1)
}"#, 0);
    typed_case!(does_not_report_unused_overridden_invoke_operator, "", r#"interface I {
    operator fun invoke(): String
}
class A : I {
    override operator fun invoke() = "A"
}"#, 0);
    typed_case!(does_not_report_used_operator_methods_when_used_with_the_equal_sign, "", r#"class Test {
    fun f() {
        var number: Int? = 0
        number += 1
    }
    fun f2() {
        var number: Int? = 0
        number -= 1
    }
    fun f3() {
        var number: Int? = 0
        number *= 1
    }
    fun f4() {
        var number: Int? = 0
        number /= 1
    }
    fun f5() {
        var number: Int? = 0
        number %= 1
    }
    private operator fun Int?.plus(other: Int) = 1
    private operator fun Int?.minus(other: Int) = 2
    private operator fun Int?.times(other: Int) = 3
    private operator fun Int?.div(other: Int) = 4
    private operator fun Int?.rem(other: Int) = 5
}"#, 0);
    typed_case!(does_not_report_contains_operator_function_that_is_used_as_in, "", r#"class C {
    val isInside = "bar" in listOf("foo".toRegex())

    private operator fun Iterable<Regex>.contains(a: String): Boolean {
        return any { it.matches(a) }
    }
}"#, 0);
    typed_case!(does_not_report_contains_operator_function_that_is_used_as_in_2, "", r#"class C {
    val isInside = "bar" !in listOf("foo".toRegex())

    private operator fun Iterable<Regex>.contains(a: String): Boolean {
        return any { it.matches(a) }
    }
}"#, 0);
    typed_case!(report_unused_minus_operator, "", r#"import java.util.Date
class Foo {
    companion object {
        private operator fun Date.minus(diff: Long): Date = Date(this.time - diff)
    }
}"#, 1);
    typed_case!(report_it_when_the_file_has_same_named_functions, "", r#"class Test {
    private fun f(): Int {
        return 5
    }
}

class Test2 {
    private fun f(): Int {
        return 5
    }
}"#, 2);
    typed_case!(report_it_when_the_class_has_same_named_functions, "", r#"class Test {
    val value = f(1)

    private fun f(): Int {
        return 5
    }

    private fun f(num: Int): Int {
        return num
    }

    private fun f(num: String): Int {
        return num.toInt()
    }
}"#, 2);
    typed_case!(report_it_when_the_class_has_same_named_extension_functions, "", r#"class Test {
    val value = 1.f()

    private fun f(): Int {
        return 5
    }

    private fun Int.f(): Int {
        return this
    }

    private fun String.f(): Int {
        return toInt()
    }
}"#, 2);
    typed_case!(does_not_report_unused_operators, "", r#"class Test {
    private operator fun Foo.plus(other: Foo): Foo = Foo(value + other.value)

    inner class Foo(val value: Int) {
        fun double(): Foo = this + this
    }
}"#, 0);
    typed_case!(report_unused_operators, "", r#"class Test {
    private operator fun Foo.plus(other: Foo): Foo = Foo(value + other.value)
    private operator fun Foo.minus(other: Foo): Foo = Foo(value - other.value)

    inner class Foo(val value: Int) {
        fun double(): Foo = this + this
    }
}"#, 1);
    typed_case!(does_not_report_used_private_extension_functions, "", r#"class A
class B
class C(val elements: Set<B>, val flag: Boolean)

class Test {
    private fun A.someMethod(
          param1: B,
          param2: Boolean = true
      ) = someMethod(setOf(param1), param2)

    private fun A.someMethod(
          param1: Set<B>,
          param2: Boolean = true
      ) = C(param1, param2)

    fun main() {
        val aInstance = A()
        aInstance.someMethod(B(), true)
        aInstance.someMethod(setOf(B(), B()), false)
    }
}"#, 0);
    typed_case!(does_not_report_used_private_extension_functions_on_java_classes, "", r#"import java.io.File

class Test {
    private fun File.foo() {}
    private fun String.foo() {}
    
    fun bar(files: List<File>, strings: List<String>) {
        files.forEach { it.foo() }
        strings.forEach { it.foo() }
    }
}"#, 0);
    typed_case!(does_not_report_used_private_overloaded_functions_referenced_via_callable_reference, "", r#"class Test {
    private fun foo() {}
    private fun foo(x: Int) {}
    
    fun bar() {
        val ref1: () -> Unit = ::foo
        val ref2: (Int) -> Unit = ::foo
    }
}"#, 0);
    typed_case!(does_not_report_used_private_getvalue_and_setvalue_operator_functions, "", r#"import kotlin.reflect.KProperty

class Test {
    var delegated by "Hello"

    private operator fun String.getValue(test: Test, prop: KProperty<*>): String {
        return "working"
    }

    private operator fun String.setValue(test: Test, prop: KProperty<*>, value: String) {
        error("setValue")
    }
}"#, 0);
    typed_case!(does_not_report_getvalue_and_setvalue_operator_function_parameters, "", r#"import kotlin.reflect.KProperty

class SingleAssign<String> {

    operator fun getValue(thisRef: Any?, property: KProperty<*>): kotlin.String {
        return ""
    }

    operator fun setValue(thisRef: Any?, property: KProperty<*>, value: String) {
    }
}"#, 0);
    typed_case!(reports_unused_private_getvalue_and_setvalue_operator_functions, "", r#"import kotlin.reflect.KProperty

class Test {
    private operator fun String.getValue(test: Test, prop: KProperty<*>): String {
        return "working"
    }

    private operator fun String.setValue(test: Test, prop: KProperty<*>, value: String) {
        error("setValue")
    }
}"#, 2);
    typed_case!(report_used_private_list_get_operator_function_declared_in_a_class_called_by_operator, "", r#"class StringWrapper(
    val s: String
)

class TestWrapper {
    private operator fun List<StringWrapper>.get(s: String) =
        this.firstOrNull { it.s == s }
}"#, 1);
    typed_case!(doesn_t_report_used_private_list_get_operator_function_declared_in_a_class_called_by_operator, "", r#"class StringWrapper(
    val s: String
)

class TestWrapper(
    private val strings: List<StringWrapper>
) {
    fun getWrapperForString(s: String) = strings[s]

    private operator fun List<StringWrapper>.get(s: String) =
        this.firstOrNull { it.s == s }
}"#, 0);
    typed_case!(doesn_t_report_used_private_list_get_operator_function_declared_in_a_class_called_by_operator_multiple_parameters, "", r#"class StringWrapper(
    val s: String
)

class TestWrapper(
    private val strings: List<StringWrapper>
) {
    fun getWrapperForString(a: String, b: String) = strings[a, b]

    private operator fun List<StringWrapper>.get(a: String, b: String) =
        this.firstOrNull { it.s == b }
}"#, 0);
    typed_case!(doesn_t_report_used_private_list_get_operator_function_declared_in_a_class_called_directly, "", r#"class StringWrapper(
    val s: String
)

class TestWrapper(
    private val strings: List<StringWrapper>
) {
    fun getWrapperForString(s: String) = strings.get(s)

    private operator fun List<StringWrapper>.get(s: String) =
        this.firstOrNull { it.s == s }
}"#, 0);
    typed_case!(report_used_private_list_get_operator_function_declared_in_a_file_called_by_operator, "", r#"class StringWrapper(
    val s: String
)

private operator fun List<StringWrapper>.get(s: String) =
    this.firstOrNull { it.s == s }"#, 1);
    typed_case!(doesn_t_report_used_private_list_get_operator_function_declared_in_a_file_called_by_operator, "", r#"class StringWrapper(
    val s: String
)

class Test(
    private val strings: List<StringWrapper>
) {
    fun getWrapperForString(s: String) = strings[s]
}

private operator fun List<StringWrapper>.get(s: String) =
    this.firstOrNull { it.s == s }"#, 0);
    typed_case!(doesn_t_report_used_private_list_get_operator_function_declared_in_a_file_called_directly, "", r#"class StringWrapper(
    val s: String
)

class Test(
    private val strings: List<StringWrapper>
) {
    fun getWrapperForString(s: String) = strings.get(s)
}

private operator fun List<StringWrapper>.get(s: String) =
    this.firstOrNull { it.s == s }"#, 0);

}
