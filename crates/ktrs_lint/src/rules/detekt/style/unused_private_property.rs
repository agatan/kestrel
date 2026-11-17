//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnusedPrivateProperty.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use std::collections::HashSet;

use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "UnusedPrivateProperty", rule_set: "style", description: "Property is unused and should be removed.", active_by_default: true, requires_types: true, autocorrect: false },
        create: |meta, config: &Config| {
            let allowed = config.str_or("allowedNames", "ignored|expected|serialVersionUID");
            let allowed_names = JavaRegex::new(&allowed).unwrap_or_else(|e| crate::rules::detekt::common::invalid_config(meta, "allowedNames", e));
            Box::new(UnusedPrivateProperty { meta: meta.clone(), allowed_names, detekt1: crate::detekt1::emulates_1x(config) })
        },
    }
}

struct UnusedPrivateProperty {
    meta: RuleMeta,
    allowed_names: JavaRegex,
    /// detekt 1.23.8's rule ([`detekt1_unused`]), without type resolution.
    detekt1: bool,
}

impl Rule for UnusedPrivateProperty {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        if self.detekt1 {
            for p in detekt1_unused(ctx, &self.allowed_names) {
                let message = format!("Private property `{}` is unused.", t.name(p).unwrap_or("<no name provided>"));
                match t.name_identifier(p) {
                    Some(n) => {
                        let r = t.node(n);
                        ctx.report_range(p, r.start, r.end, message);
                    }
                    None => ctx.report(p, message),
                }
            }
            return;
        }
        let Some(sem) = ctx.semantic() else { return };
        let mut top_level = Vec::new();
        let mut class_properties = Vec::new();
        let mut constructor_parameters = Vec::new();
        for &c in ctx.nodes(PRIMARY_CONSTRUCTOR) {
            let class = t.parent(c).filter(|p| t.kind(*p) == CLASS);
            let expect = class.is_some_and(|k| t.has_modifier(k, EXPECT_KEYWORD));
            let data_or_value = class.is_some_and(|k| t.is_data(k) || t.has_modifier(k, VALUE_KEYWORD) || t.has_modifier(k, INLINE_KEYWORD));
            for p in t.value_parameters(c) {
                if (t.is_private(p) || !t.has_val_or_var(p)) && !expect && !data_or_value {
                    if t.has_val_or_var(p) {
                        class_properties.push(p);
                    } else {
                        constructor_parameters.push(p);
                    }
                }
            }
        }
        for &c in ctx.nodes(SECONDARY_CONSTRUCTOR) {
            constructor_parameters.extend(t.value_parameters(c));
        }
        for &p in ctx.nodes(PROPERTY) {
            if !t.is_private(p) {
                continue;
            }
            if t.is_top_level(p) {
                top_level.push(p);
            } else {
                class_properties.push(p);
            }
        }
        let mut used_top_level = HashSet::new();
        let mut used_class = HashSet::new();
        let mut used_constructor = HashSet::new();
        let mut record = |reference: NodeId, symbol: ktrs_semantic::Symbol<'_>| {
            let kind = symbol.kind();
            let Some(psi) = symbol.declaration_node() else { return };
            let is_constructor_parameter = kind == ktrs_semantic::SymbolKind::ValueParameter
                && t.parent(psi).and_then(|l| t.parent(l)).is_some_and(|c| matches!(t.kind(c), PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR));
            let is_private_property = kind == ktrs_semantic::SymbolKind::Property && symbol.visibility() == ktrs_semantic::Visibility::Private;
            if !is_private_property && !is_constructor_parameter {
                return;
            }
            match t.kind(psi) {
                PROPERTY if t.is_top_level(psi) => {
                    used_top_level.insert(psi);
                }
                PROPERTY => {
                    used_class.insert(psi);
                }
                VALUE_PARAMETER if t.has_val_or_var(psi) => {
                    if !is_in_property_initializer(t, reference, psi) {
                        used_class.insert(psi);
                    }
                }
                _ => {
                    used_constructor.insert(psi);
                }
            }
        };
        for &r in ctx.nodes(REFERENCE_EXPRESSION) {
            if let Some(s) = sem.reference(r) {
                record(r, s);
            }
        }
        for &c in ctx.nodes(CALL_EXPRESSION) {
            let Some(list) = t.value_argument_list(c) else { continue };
            for a in t.children(list).filter(|x| t.kind(*x) == VALUE_ARGUMENT) {
                if let Some(s) = t.argument_expression(a).filter(|e| t.kind(*e) == REFERENCE_EXPRESSION).and_then(|e| sem.reference(e)) {
                    record(c, s);
                }
            }
        }
        let mut found = Vec::new();
        for p in class_properties {
            if !used_class.contains(&p) {
                found.push((p, "Private property"));
            }
        }
        for p in constructor_parameters {
            if !used_constructor.contains(&p) {
                found.push((p, "Constructor parameter"));
            }
        }
        for p in top_level {
            if !used_top_level.contains(&p) {
                found.push((p, "Private top level property"));
            }
        }
        for (p, what) in found {
            let name = t.name(p).unwrap_or("<no name provided>");
            if self.allowed_names.matches(name) {
                continue;
            }
            let message = format!("{what} `{name}` is unused.");
            match t.name_identifier(p) {
                Some(n) => {
                    let r = t.node(n);
                    ctx.report_range(p, r.start, r.end, message);
                }
                None => ctx.report(p, message),
            }
        }
    }
}

/// detekt 1.23.8 `UnusedPrivatePropertyVisitor`, by name: private member and top-level
/// properties, local properties, loop variables, non-property (or private) primary constructor
/// parameters (not of `expect`, data, value or inline classes, nor of `actual` constructors) and
/// secondary constructor parameters whose name is not the text of any reference expression of
/// the file outside the package and import directives.
fn detekt1_unused(ctx: &FileContext<'_>, allowed_names: &JavaRegex) -> Vec<NodeId> {
    let t = ctx.tree;
    let mut candidates = Vec::new();
    for &p in ctx.nodes(VALUE_PARAMETER) {
        if t.parent(p).is_some_and(|f| t.kind(f) == FOR) {
            match t.first_child_of_kind(p, DESTRUCTURING_DECLARATION) {
                Some(d) => candidates.extend(t.children(d).filter(|e| t.kind(*e) == DESTRUCTURING_DECLARATION_ENTRY)),
                None => candidates.push(p),
            }
        }
    }
    for &c in ctx.nodes(PRIMARY_CONSTRUCTOR) {
        let class = t.parent(c).filter(|p| t.kind(*p) == CLASS);
        let expect = class.is_none_or(|k| t.has_modifier(k, EXPECT_KEYWORD));
        let data_or_value = class.is_some_and(|k| t.is_data(k) || t.has_modifier(k, VALUE_KEYWORD) || t.has_modifier(k, INLINE_KEYWORD));
        let actual = t.has_modifier(c, ACTUAL_KEYWORD);
        candidates.extend(t.value_parameters(c).into_iter().filter(|p| (t.is_private(*p) || (!t.has_val_or_var(*p) && !actual)) && !expect && !data_or_value));
    }
    for &c in ctx.nodes(SECONDARY_CONSTRUCTOR) {
        candidates.extend(t.value_parameters(c));
    }
    for &p in ctx.nodes(PROPERTY) {
        if (t.is_private(p) && (t.is_member(p) || t.is_top_level(p))) || t.is_local(p) {
            candidates.push(p);
        }
    }
    let accessed: HashSet<&str> = ctx
        .nodes(REFERENCE_EXPRESSION)
        .iter()
        .filter(|r| t.ancestor_of_kind(**r, PACKAGE_DIRECTIVE).is_none() && t.ancestor_of_kind(**r, IMPORT_DIRECTIVE).is_none())
        .map(|r| t.node_text(*r).trim_matches('`'))
        .collect();
    candidates.into_iter().filter(|p| t.name(*p).is_some_and(|n| !allowed_names.matches(n) && !accessed.contains(n))).collect()
}

/// `isInPropertyInitializer(parameter)`.
fn is_in_property_initializer(t: &SyntaxTree, reference: NodeId, parameter: NodeId) -> bool {
    // `isExplicitPropertyReference`.
    if let Some(p) = t.parent(reference) {
        let explicit = match t.kind(p) {
            CALLABLE_REFERENCE_EXPRESSION => t.children(p).filter(|c| crate::psi::is_expression(t.kind(*c))).last() == Some(reference),
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => t.selector_expression(p) == Some(reference),
            _ => false,
        };
        if explicit {
            return false;
        }
    }
    let parameter_class = t.containing_class_or_object(parameter);
    let mut property = t.strict_parent_of_kinds(reference, &[PROPERTY]);
    while let Some(p) = property {
        if !t.is_local(p) && t.containing_class_or_object(p) == parameter_class {
            if let Some(init) = t.initializer(p) {
                let r = t.node(reference);
                let i = t.node(init);
                if i.start <= r.start && r.end <= i.end {
                    return true;
                }
            }
        }
        property = t.strict_parent_of_kinds(p, &[PROPERTY]);
    }
    false
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnusedPrivatePropertySpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    // Regressions: a variable-as-function call references the property, not just `invoke`.
    typed_case!(constructor_property_named_by_an_argument_is_used, "", r#"class Foo(private val text: String) {
    val count: Int = text.length
}
fun make() = Foo(text = "a")"#, 0);
    typed_case!(implicit_invoke_generic_constructor_property, "", r#"
class A<T, R>(private val f: (R) -> T) { fun g(r: R): T = f(r) }
"#, 0);
    typed_case!(implicit_invoke_default_constructor_property, "", r#"
class B(private val now: () -> Long = System::nanoTime) { fun h() = now() - 1 }
"#, 0);
    typed_case!(implicit_invoke_member_and_top_level_properties, "", r#"
private val top: () -> Int = { 1 }
class A {
    private val f: () -> Int = { 2 }
    fun g() = f() + top()
}
"#, 0);
    typed_case!(implicit_invoke_constructor_parameter, "", r#"
class A(f: () -> Int) { val result = f() }
"#, 0);
    typed_case!(implicit_invoke_only_in_property_initializer, "", r#"
class A(private val f: () -> Int) { val result = f() }
"#, 1);
    typed_messages!(implicit_invoke_shadowing_keeps_property_unused, "", r#"
class A(private val f: () -> Int) {
    fun g(f: () -> Int) = f()
}
"#, ["Private property `f` is unused."]);

    typed_case!(reports_an_unused_member, "", r#"class Test {
    private val unused = "This is not used"

    fun use() {
        println("This is not using a property")
    }
}"#, 1);
    typed_case!(does_not_reports_when_used_in_guard_clause, "", r#"class Test {
    private val used = true

    fun use() {
        val a = '1'.digitToInt() + 1
        val c = false
        when (a) {
            1 if used -> Unit
            2      -> if (c) Unit else Unit
        }
    }
}"#, 0);
    typed_case!(does_not_report_unused_public_properties, "", r#"class Test {
    val unused = "This is not used"

    fun use() {
        println("This is not using a property")
    }
}"#, 0);
    typed_case!(does_not_report_used_properties, "", r#"class Test {
    private val used = "This is used"

    fun use() {
        println(used)
    }
}"#, 0);
    typed_case!(does_not_report_used_properties_but_reports_unused_properties, "", r#"class Test {
    private val used = "This is used"
    private val unused = "This is not used"

    fun use() {
        println(used)
    }
}"#, 1);
    #[test]
    #[should_panic(expected = "allowedNames")]
    fn does_fail_when_enabled_with_invalid_regex() {
        let config = crate::Config::from_yaml_str("allowedNames: '*foo'").expect("yaml");
        let p = super::provider();
        let _ = (p.create)(&p.meta, &config);
    }
    typed_case!(not_reports_class_property_when_unused_with_local_variable_with_same_name, "", r#"class Test {
    private val commonVal = "This is used"

    fun use() {
        val commonVal = 1
        println(this.commonVal)
    }
}"#, 0);
    typed_starts!(does_report_local_fun_variable_is_used_instead_of_property_in_local_class, "", r#"fun test() {
    val commonVal = 1
    class LocalClass {
        private val commonVal: Int = 42
        fun foo() = println(commonVal)
    }
}"#, [(4, 21)]);
    typed_case!(reports_multiple_unused_properties, "", r#"class UnusedPrivatePropertyPositive {
    private val unusedField = 5
    val publicField = 2
    private val clashingName = 4
    private fun unusedFunction() {
        val unusedLocal = 5
    }
}"#, 2);
    typed_case!(reports_an_unused_member_2, "", r#"class Test {
    private val unused = "This is not used"

    fun use() {
        val used = "This is used"
        println(used)
    }
}"#, 1);
    typed_case!(does_not_report_used_properties_2, "", r#"class Test {
    private val used = "This is used"

    fun use() {
        val text = used
        println(text)
    }
}"#, 0);
    typed_case!(does_not_report_used_properties_and_properties, "", r#"class C {
    val myNumber = 5

    fun publicFunction(usedParam: String) {
        println(usedParam)
        println("Hello " ext "World" ext "!")
        println(::doubleColonObjectReferenced)
        println(this::doubleColonThisReferenced)
    }

    fun usesAllowedNames() {
        for ((index, _) in mapOf(0 to 0, 1 to 1, 2 to 2)) {  // unused but allowed name
            println(index)
        }
        try {
        } catch (_: OutOfMemoryError) { // unused but allowed name
        }
    }

    private fun doubleColonThisReferenced() {}

    companion object {
        private infix fun String.ext(other: String): String {
            return this + other
        }

        private fun doubleColonObjectReferenced() {}
    }
}"#, 0);
    typed_case!(
        does_not_report_used_private_classes,
        "",
        "private class PC { // used private class\n    companion object {\n        internal const val THE_CONST = \"\" // used private const\n\n        object OO {\n            const val BLA = 4\n        }\n    }\n}\n\ninternal fun libraryFunction() = run {\n    val o: Function1<Any, Any> = object : Function1<Any, Any> {\n        override fun invoke(p1: Any): Any { // unused but overridden param\n            throw UnsupportedOperationException(\"not implemented\")\n        }\n    }\n    println(o(\"$\\{PC.Companion.OO.BLA.toString()}\"))\n}",
        0
    );
    typed_case!(reports_multiple_unused_properties_2, "", r#"object UnusedPrivateMemberPositiveObject {
    private const val unusedObjectConst = 2
    private val unusedField = 5
    private val clashingName = 5
    val useForClashingName = clashingName
    private val unusedObjectField = 4

    object Foo {
        private val unusedNestedVal = 1
    }
}"#, 4);
    typed_case!(does_not_report_public_properties, "", r#"object O { // public
    const val NUMBER = 5 // public
}

private object PO { // private, but constants may be used
    const val TEXT = "text"
}"#, 0);
    typed_case!(does_not_report_properties_used_by_other_properties, "", r#"class Test {
    private val used = "This is used"
    private val text = used

    fun use() {
        println(text)
    }
}"#, 0);
    typed_case!(does_not_report_properties_used_by_inner_classes, "", r#"class Test {
    private val unused = "This is not used"

    inner class Something {
        val test = unused
    }
}"#, 0);
    typed_case!(not_report_top_level_public_properties, "", r#"val notUsedTopLevelVal = 1
fun using(){
  println("foo")
}"#, 0);
    typed_starts!(reports_top_level_properties_if_they_are_unused, "", r#"private val usedTopLevelVal = 1
private const val unusedTopLevelConst = 1
private val unusedTopLevelVal = usedTopLevelVal"#, [(2, 19), (3, 13)]);
    typed_case!(not_report_when_top_level_properties_are_used_in_function, "", r#"private val usedTopLevelVal = 1
fun using(){
  println(usedTopLevelVal)
}"#, 0);
    typed_case!(report_when_top_level_properties_have_same_name_as_function_parameter, "", r#"private val foo = 1
fun using (foo:Int) {
  println(foo)
}"#, 1);
    typed_case!(not_report_ignored_private_properties_in_top_level, "", r#"private val foo = 2 // not ignored
private val ignored = 3 // ignored   "#, 1);
    typed_case!(does_not_report_the_unused_private_property, "", r#"class Test {
    private val ignored = ""
}"#, 0);
    typed_starts!(should_report_for_local_classes_with_same_name_and_property, "", r#"fun containerFunction() {
    class Foo(private val value: Int)
}

fun containerFunction1() {
    class Foo(private val value: Int)
}"#, [(2, 27), (6, 27)]);
    typed_starts!(does_proper_class_when_variable_is_common, "", r#"class Class {
    private val commonVal: Int = 0
    inner class LocalClass1 {
        private val commonVal: Int = 0
        inner class LocalClass2 {
            private val commonVal: Int = 0
            fun test() = println(this@LocalClass1.commonVal)
        }
    }
}"#, [(2, 17), (6, 25)]);
    typed_case!(reports_unused_nested_private_property, "", r#"class Test {
    class Inner {
        private val unused = 1
    }
}"#, 1);
    typed_case!(does_not_report_used_nested_private_property, "", r#"class Test {
    class Inner {
        private val used = 1
        fun someFunction() = used
    }
}"#, 0);
    typed_case!(does_not_report_annotated_private_constructor_properties, "", r#"class Test(@Suppress("UnusedPrivateProperty") private val foo: String) {}"#, 0);
    typed_messages!(reports_private_constructor_properties_without_annotation, "", r#"class Test(
    @Suppress("UnusedPrivateProperty") private val foo: String,
    private val bar: String
) {}"#, ["Private property `bar` is unused."]);
    typed_case!(does_not_report_private_constructor_properties_in_annotated_class, "", r#"@Suppress("UnusedPrivateProperty")
class Test(
    private val foo: String,
    private val bar: String
) {}"#, 0);
    typed_case!(does_not_report_private_constructor_properties_in_class_with_annotated_outer_class, "", r#"@Suppress("UnusedPrivateProperty")
class Test(
    private val foo: String,
    private val bar: String
) {
    class InnerTest(
        private val baz: String
    ) {}
}"#, 0);
    typed_case!(does_not_report_annotated_private_properties, "", r#"class Test {
    @Suppress("UnusedPrivateProperty") private val foo: String = "foo"
}"#, 0);
    typed_messages!(reports_private_properties_without_annotation, "", r#"class Test {
    @Suppress("UnusedPrivateProperty") private val foo: String = "foo"
    private val bar: String = "bar"
}"#, ["Private property `bar` is unused."]);
    typed_case!(does_not_report_private_properties_in_annotated_class, "", r#"@Suppress("UnusedPrivateProperty")
class Test {
    private val foo: String = "foo"
    private val bar: String = "bar"
}"#, 0);
    typed_case!(does_not_report_private_properties_in_class_with_annotated_outer_class, "", r#"@Suppress("UnusedPrivateProperty")
class Test {
    private val foo: String = "foo"
    private val bar: String = "bar"
    
    @Suppress("UnusedPrivateProperty")
    class InnerTest {
        private val baz: String = "baz"
    }
}"#, 0);
    typed_case!(should_not_report_unused_actual_fields_defined_as_parameters_of_primary_constructors, "", r#"actual class Foo actual constructor(actual val bar: String) {}"#, 0);
    typed_case!(reports_unused_private_fields_defined_as_parameters_of_primary_constructors, "", r#"actual class Foo actual constructor(private val bar: String) {}"#, 1);
    typed_case!(reports_unused_vararg_parameter, "", r#"class Test(vararg unused: Any)"#, 1);
    typed_case!(not_reports_used_vararg_parameter, "", r#"open class Parent(private vararg val unused: Any)
class Child(private vararg val used: Any) : Parent(used)"#, 1);
    typed_case!(not_reports_ignored_vararg_parameter, "", r#"open class Super(private vararg val ignored: Any)
class Foo(private vararg val used: Any) : Super(used)"#, 0);
    typed_case!(
        reports_destructuring_vararg_parameters,
        "",
        "class TestConfig(val foo: String, vararg pairs: Pair<String, Any>) : Config {\n    val values: Map<String, Any> = mapOf(*pairs)\n}",
        0
    );
    typed_case!(reports_unused_private_property, "", r#"class Test(private val unused: Any)"#, 1);
    #[test]
    fn reports_for_multiple_classes_with_same_properties_name_in_the_same_file() {
        let code = "class C(initial:Int = 0){\n\nconstructor(c:Float, d:Float):this(c.toInt()){\n   println(c)\n}\n  \n}";
        let Some(issues) = crate::rules::detekt::test_util::lint_typed(super::provider(), "", code) else { return };
        assert!(!issues.is_empty());
    }

    typed_case!(does_not_report_public_property, "", r#"class Test(val unused: Any)"#, 0);
    typed_case!(does_not_report_private_property_used_in_init_block, "", r#"class Test(private val used: Any) {
    init { used.toString() }
}"#, 0);
    typed_case!(does_not_report_private_property_used_in_function, "", r#"class Test(private val used: Any) {
    fun something() {
        used.toString()
    }
}"#, 0);
    typed_case!(reports_constructor_property_used_only_to_initialize_another_property, "", r#"class Foo(private val text: String) {
    val count: Int = text.length
}"#, 1);
    typed_case!(reports_constructor_property_used_by_local_property_inside_another_property_initializer, "", r#"class Foo(private val text: String) {
    val count: Int = run {
        val local = text.length
        local
    }
}"#, 1);
    typed_case!(reports_constructor_property_captured_by_anonymous_object_in_another_property_initializer, "", r#"class Foo(private val text: String) {
    val holder = object {
        val count: Int = text.length
    }
}"#, 1);
    typed_case!(does_not_report_constructor_property_used_in_a_local_property_initializer, "", r#"class Foo(private val text: String) {
    fun length(): Int {
        val count = text.length
        return count
    }
}"#, 0);
    typed_case!(does_not_report_constructor_property_referenced_with_explicit_this_in_a_property_initializer, "", r#"class Foo(private val text: String) {
    val count: Int = this.text.length
}"#, 0);
    typed_case!(does_not_report_constructor_property_accessed_on_another_instance_in_a_property_initializer, "", r#"class Foo(private val text: String, other: Foo?) {
    val count: Int = other?.text?.length ?: 0
}"#, 0);
    typed_case!(does_not_report_constructor_property_callable_reference_in_a_property_initializer, "", r#"class Foo(private val text: String) {
    val reference = this::text
}"#, 0);
    typed_case!(does_not_report_constructor_property_referenced_by_an_inner_class_property_initializer, "", r#"class Foo(private val text: String) {
    inner class Bar {
        val count: Int = text.length
    }
}"#, 0);
    typed_case!(does_not_report_constructor_property_referenced_by_a_local_class_property_initializer, "", r#"class Foo(private val text: String) {
    fun length(): Int {
        class Bar {
            val count: Int = text.length
        }
        return Bar().count
    }
}"#, 0);
    typed_case!(does_not_report_unused_private_property_in_data_class_6142, "", r#"data class Foo(
    private val foo: Int,
    private val bar: String,
)"#, 0);
    typed_case!(does_not_report_unused_private_property_in_data_class_with_named_constructor, "", r#"data class Foo constructor(
    private val foo: Int,
    private val bar: String,
)"#, 0);
    typed_case!(does_not_report_unused_private_property_in_value_or_inline_class, "", r#"@JvmInline value class Foo(private val value: String)
inline class Bar(private val value: String)"#, 0);
    typed_case!(reports_unused_parameter, "", r#"class Test(unused: Any)"#, 1);
    typed_case!(does_not_report_used_parameter_for_calling_super, "", r#"open class Parent(val ignored: Any)
class Test(used: Any) : Parent(used)"#, 0);
    typed_case!(does_not_report_used_parameter_in_init_block, "", r#"class Test(used: Any) {
    init {
        used.toString()
    }
}"#, 0);
    typed_case!(does_not_report_used_parameter_to_initialize_property, "", r#"class Test(used: Any) {
    val usedString = used.toString()
}"#, 0);
    typed_case!(reports_parameter_used_for_delegation, "", r#"interface Detektion
class DelegatingResult(
    result: Detektion,
    val findings: Map<Any,Any>
) : Detektion by result"#, 0);
    typed_case!(report_unused_parameters_in_secondary_constructors, "", r#"private class ClassWithSecondaryConstructor {
    constructor(used: Any, unused: Any) {
        used.toString()
    }

    constructor(used: Any)
}"#, 2);

    /// detekt-cli 1.23.8 on this file reports `unusedLocal`, `p` and `q` (by name: `mode` and
    /// `cacheSize` are used, also in initializers, and `x` is used as a name elsewhere).
    #[test]
    fn detekt1_matches_names() {
        let code = r#"class A(private val mode: Int?, private val cacheSize: Int, p: Int) {
    private val suffix = buildString { mode?.let { append(it) } }
    private val delegate = object : java.util.LinkedHashMap<String, Int>() {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Int>?): Boolean = size >= cacheSize
    }
    private val x = 1
    fun f(): Int {
        val unusedLocal = 2
        for (q in 1..2) println(1)
        return suffix.length + delegate.size
    }
}

fun g(x: Int) = x
"#;
        // Untyped in 1.x (`detekt1::rules` relabels the provider so).
        let mut provider = super::provider();
        provider.meta.requires_types = false;
        let issues = crate::rules::detekt::test_util::lint_1x(provider, "allowedNames: '_|ignored|expected|serialVersionUID'", code);
        assert_eq!(crate::rules::detekt::test_util::messages(&issues), ["Private property `p` is unused.", "Private property `unusedLocal` is unused.", "Private property `q` is unused."]);
    }
}

