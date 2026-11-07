//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnusedPrivateClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use rustc_hash::FxHashSet;

use super::util_part1::imported_fq_name;
use crate::config::Config;
use crate::psi::{unquote, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnusedPrivateClass",
            rule_set: "style",
            description: "Private class is unused and should be removed.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnusedPrivateClass { meta: meta.clone() }),
    }
}

struct UnusedPrivateClass {
    meta: RuleMeta,
}

const TYPE_ELEMENTS: &[ktrs_syntax::SyntaxKind] = &[USER_TYPE, NULLABLE_TYPE, FUNCTION_TYPE, DYNAMIC_TYPE, INTERSECTION_TYPE];

/// `KtNullableType.innerType` or the element itself.
fn or_inner_type(t: &SyntaxTree, type_element: NodeId) -> NodeId {
    if t.kind(type_element) == NULLABLE_TYPE {
        t.child_of_kinds(type_element, TYPE_ELEMENTS).unwrap_or(type_element)
    } else {
        type_element
    }
}

/// `KtTypeElement.typeArgumentsAsTypes` (`None` entries are star projections).
fn type_arguments_as_types(t: &SyntaxTree, type_element: NodeId) -> Vec<Option<NodeId>> {
    match t.kind(type_element) {
        USER_TYPE => match t.first_child_of_kind(type_element, TYPE_ARGUMENT_LIST) {
            Some(list) => t.children_of_kind(list, TYPE_PROJECTION).map(|p| t.first_child_of_kind(p, TYPE_REFERENCE)).collect(),
            None => Vec::new(),
        },
        NULLABLE_TYPE => match t.child_of_kinds(type_element, TYPE_ELEMENTS) {
            Some(inner) => type_arguments_as_types(t, inner),
            None => Vec::new(),
        },
        FUNCTION_TYPE => {
            let mut v = Vec::new();
            if let Some(r) = t.first_child_of_kind(type_element, FUNCTION_TYPE_RECEIVER) {
                v.push(t.first_child_of_kind(r, TYPE_REFERENCE));
            }
            if let Some(list) = t.first_child_of_kind(type_element, VALUE_PARAMETER_LIST) {
                v.extend(t.children_of_kind(list, VALUE_PARAMETER).map(|p| t.first_child_of_kind(p, TYPE_REFERENCE)));
            }
            v.push(t.first_child_of_kind(type_element, TYPE_REFERENCE));
            v.into_iter().filter(|r| r.is_some()).collect()
        }
        _ => Vec::new(),
    }
}

/// `registerAccess(typeReference)`.
fn register_access<'t>(t: &'t SyntaxTree, type_ref: NodeId, named: &mut FxHashSet<&'t str>) {
    let type_element = t.type_element(type_ref);
    // The actual type of the reference (e.g. Foo, Foo?).
    let inner = match type_element {
        Some(e) if t.kind(e) == NULLABLE_TYPE => or_inner_type(t, e),
        _ => type_ref,
    };
    named.insert(t.node_text(inner));
    let Some(type_element) = type_element else { return };
    // The type with generics (e.g. Foo<Any>, Foo<Any>?).
    let element = or_inner_type(t, type_element);
    if t.kind(element) == USER_TYPE {
        if let Some(name) = t.user_type_referenced_name(element) {
            named.insert(name);
        }
    }
    // Generic arguments of other types (e.g. List<Foo>, List<Foo?>), recursively.
    for arg in type_arguments_as_types(t, type_element).into_iter().flatten() {
        match t.type_element(arg).filter(|e| t.kind(*e) == NULLABLE_TYPE) {
            Some(nullable) => {
                named.insert(t.node_text(or_inner_type(t, nullable)));
            }
            None => {
                named.insert(t.node_text(arg));
                register_access(t, arg, named);
            }
        }
    }
}

fn looks_like_a_class_name(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_uppercase)
}

/// `checkReceiverForClassUsage`: a simple name receiver that looks like a class name.
fn check_receiver<'t>(t: &'t SyntaxTree, receiver: Option<NodeId>, named: &mut FxHashSet<&'t str>) {
    if let Some(r) = receiver.filter(|r| t.kind(*r) == REFERENCE_EXPRESSION) {
        let text = t.node_text(r);
        if looks_like_a_class_name(text) {
            named.insert(text);
        }
    }
}

/// `KtNamedDeclaration.fqName`: package, enclosing classes/objects and the name; `None` for local
/// declarations.
fn fq_name_segments<'t>(t: &'t SyntaxTree, decl: NodeId, package: &'t str) -> Option<Vec<&'t str>> {
    let mut names = vec![t.name(decl).unwrap_or(if t.is_companion(decl) { "Companion" } else { "<no name provided>" })];
    let mut cur = decl;
    loop {
        let parent = t.parent(cur)?;
        match t.kind(parent) {
            KT_FILE => break,
            CLASS_BODY => {
                let owner = t.parent(parent).filter(|o| matches!(t.kind(*o), CLASS | OBJECT_DECLARATION) && !t.is_object_literal(*o))?;
                names.push(t.name(owner).unwrap_or(if t.is_companion(owner) { "Companion" } else { "<no name provided>" }));
                cur = owner;
            }
            _ => return None,
        }
    }
    let mut segments: Vec<&str> = if package.is_empty() { Vec::new() } else { package.split('.').collect() };
    segments.extend(names.into_iter().rev());
    Some(segments)
}

impl Rule for UnusedPrivateClass {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let private_classes: Vec<NodeId> =
            ctx.nodes(CLASS).iter().chain(ctx.nodes(ENUM_ENTRY)).copied().filter(|c| t.is_private(*c)).collect();
        if private_classes.is_empty() {
            return;
        }
        let mut named: FxHashSet<&str> = FxHashSet::default();
        for kind in [CLASS, OBJECT_DECLARATION] {
            for &c in ctx.nodes(kind) {
                for entry in t.super_type_list_entries(c) {
                    if let Some(r) = t.super_type_entry_type_reference(entry) {
                        register_access(t, r, &mut named);
                    }
                }
            }
        }
        for &entry in ctx.nodes(ANNOTATION_ENTRY) {
            if let Some(r) = t.annotation_type_reference(entry) {
                named.insert(t.node_text(r));
            }
        }
        for &p in ctx.nodes(VALUE_PARAMETER) {
            if let Some(r) = t.first_child_of_kind(p, TYPE_REFERENCE) {
                register_access(t, r, &mut named);
            }
        }
        for kind in [FUN, PROPERTY] {
            for &d in ctx.nodes(kind) {
                if let Some(r) = t.type_reference(d) {
                    register_access(t, r, &mut named);
                }
            }
        }
        for &f in ctx.nodes(FUNCTION_TYPE) {
            if let Some(r) = t.first_child_of_kind(f, TYPE_REFERENCE) {
                register_access(t, r, &mut named);
            }
        }
        for kind in [BINARY_WITH_TYPE, IS_EXPRESSION] {
            for &e in ctx.nodes(kind) {
                if let Some(r) = t.first_child_of_kind(e, TYPE_REFERENCE) {
                    register_access(t, r, &mut named);
                }
            }
        }
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if let Some(c) = t.callee_expression(call) {
                named.insert(t.node_text(c));
            }
            if let Some(list) = t.first_child_of_kind(call, TYPE_ARGUMENT_LIST) {
                for proj in t.children_of_kind(list, TYPE_PROJECTION) {
                    if let Some(r) = t.first_child_of_kind(proj, TYPE_REFERENCE) {
                        register_access(t, r, &mut named);
                    }
                }
            }
        }
        for kind in [CALLABLE_REFERENCE_EXPRESSION, CLASS_LITERAL_EXPRESSION] {
            for &e in ctx.nodes(kind) {
                let colons = t.first_child_of_kind(e, COLONCOLON);
                let receiver = t.children(e).take_while(|c| Some(*c) != colons).find(|c| crate::psi::is_expression(t.kind(*c)));
                check_receiver(t, receiver, &mut named);
                if kind == CALLABLE_REFERENCE_EXPRESSION {
                    let callable = t.last_expression_child(e).filter(|c| colons.is_some_and(|cc| c.0 > cc.0) && t.kind(*c) == REFERENCE_EXPRESSION);
                    if let Some(c) = callable {
                        let name = unquote(t.node_text(c));
                        if looks_like_a_class_name(name) {
                            named.insert(name);
                        }
                    }
                }
            }
        }
        for &q in ctx.nodes(DOT_QUALIFIED_EXPRESSION) {
            check_receiver(t, t.receiver_expression(q), &mut named);
        }
        let imported: Vec<String> = ctx.nodes(IMPORT_DIRECTIVE).iter().filter_map(|d| imported_fq_name(t, *d)).collect();
        let package = t.package_name();
        for class in private_classes {
            let name = t.name(class).unwrap_or("<no name provided>");
            if named.contains(name) {
                continue;
            }
            // detekt compares only the common prefix (`zip`) of the imported and the class fqName.
            let used_by_import = fq_name_segments(t, class, &package).is_some_and(|segments| {
                !segments.is_empty() && imported.iter().any(|i| i.split('.').zip(segments.iter()).all(|(a, b)| a == *b))
            });
            if !used_by_import {
                ctx.report(class, format!("Private class {name} is unused."));
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnusedPrivateClassSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;
    use crate::rules::detekt::test_util::{lint, starts, trim_indent};

    fn locations(code: &str) -> Vec<(u32, u32)> {
        starts(&lint(super::provider(), &trim_indent(code)))
    }

    #[test]
    fn top_level_interfaces_should_report_them_if_not_used() {
        assert_eq!(locations("private interface Foo\nclass Bar"), vec![(1, 1)]);
    }
    #[test]
    fn top_level_private_classes_should_report_them_if_not_used() {
        assert_eq!(locations("private class Foo\nclass Bar"), vec![(1, 1)]);
    }
    #[test]
    fn top_level_private_classes_should_not_report_them_if_used_as_parent() {
        assert_eq!(locations("private open class Foo\nprivate class Bar : Foo()"), vec![(2, 1)]);
    }
    count_case!(top_level_private_classes_should_not_report_them_used_as_generic_parent_type, "", r#"
        class Bar
        private interface Foo<in T> {
            operator fun invoke(b: T): Unit
        }

        data class FooOne(val b: Bar) : Foo<Bar> {
            override fun invoke(b: Bar): Unit = Unit
        }
    "#, 0);
    count_case!(should_not_report_them_if_used_inside_a_function, "", "private class Foo\nfun something() {\n    val foo: Foo = Foo()\n}", 0);
    count_case!(should_not_report_them_if_used_as_function_parameter, "", "private class Foo\nprivate object Bar {\n  fun bar(foo: Foo) = Unit\n}", 0);
    count_case!(should_not_report_them_if_used_as_nullable_variable_type, "", "private class Foo\nprivate val a: Foo? = null", 0);
    count_case!(should_not_report_them_if_used_as_variable_type, "", "private class Foo\nprivate lateinit var a: Foo", 0);
    count_case!(should_not_report_them_if_used_as_generic_type, "", "private class Foo\nprivate lateinit var foos: List<Foo>", 0);
    count_case!(should_not_report_them_if_used_as_inner_type_parameter, "", "private val elements = listOf(42).filterIsInstance<Set<Item>>()\nprivate class Item", 0);
    count_case!(should_not_report_them_if_used_as_outer_type_parameter, "", "private val elements = listOf(42).filterIsInstance<Something<Int>>()\nprivate abstract class Something<E>: Collection<E>", 0);
    count_case!(should_not_report_them_if_used_as_generic_type_in_functions, "", r#"
        private class Foo
        private var a = bar<Foo>()

        fun <T> bar(): T {
            throw Exception()
        }
    "#, 0);
    count_case!(should_not_report_them_if_used_as_nested_generic_type, "", "private class Foo\nprivate lateinit var foos: List<List<Foo>>", 0);
    count_case!(should_not_report_them_if_used_as_type_with_generics, "", "private class Foo<T>\nprivate lateinit var foos: Foo<String>", 0);
    count_case!(should_not_report_them_if_used_as_nullable_type_with_generics, "", "private class Foo<T>\nprivate var foos: Foo<String>? = Foo()", 0);
    count_case!(should_not_report_them_if_used_as_non_argument_constructor, "", "private class Foo\nprivate val a = Foo()", 0);
    count_case!(should_not_report_them_if_used_as_constructor_with_arguments, "", "private class Foo(val a: String)\nprivate val a = Foo(\"test\")", 0);
    count_case!(should_not_report_them_if_used_as_function_return_type, "", "private class Foo(val a: String)\nprivate object Bar {\n  fun foo(): Foo? = null\n}", 0);
    count_case!(should_not_report_them_if_used_as_lambda_declaration_parameter, "", "private class Foo\nprivate val lambda: ((Foo) -> Unit)? = null", 0);
    count_case!(should_not_report_them_if_used_as_lambda_declaration_return_type, "", "private class Foo\nprivate val lambda: (() -> Foo)? = null", 0);
    count_case!(should_not_report_them_if_used_as_lambda_declaration_generic_type, "", "private class Foo\nprivate val lambda: (() -> List<Foo>)? = null", 0);
    count_case!(should_not_report_them_if_used_as_inline_object_type, "", r#"
        private abstract class Foo {
            abstract fun bar()
        }

        private object Bar {
            private fun foo() = object : Foo() {
                override fun bar() = Unit
            }
        }
    "#, 0);
    count_case!(should_not_report_them_if_used_for_type_conversion, "", "private class Foo(val bar: String)\nprivate fun f(a: Any) = a as Foo", 0);
    count_case!(should_not_report_them_if_used_for_type_checking, "", "private class Foo(val bar: String)\nprivate fun f(a: Any) = a is Foo", 0);
    count_case!(does_not_crash_when_using_wildcards_in_generics_1345, "", r#"
        import kotlin.reflect.KClass

        private class Foo
        fun bar(clazz: KClass<*>) = Unit
    "#, 1);
    count_case!(does_not_report_object_named_dot_references_1347, "", r#"
        class Test {
            val items = Item.values().map { it.text }.toList()
        }

        private enum class Item(val text: String) {
            A("A"),
            B("B"),
            C("C")
        }
    "#, 0);
    count_case!(does_not_report_classes_used_within_class_1390, "", r#"
        class UnusedPrivateClassTest {

            private data class SomeClass(val name: String)

            private data class AnotherClass(val id: Long)

            fun `verify class is used`(): Boolean {
                val instance = SomeClass(name = "test")
                return AnotherClass::class.java.simpleName == instance::class.java.simpleName
            }

            fun getSomeObject(): ((String) -> Any) = ::InternalClass
            private class InternalClass(val param: String)
        }
    "#, 0);
    count_case!(does_not_report_used_private_annotations_2093, "", r#"
        private annotation class Test1
        private annotation class Test2
        private annotation class Test3
        private annotation class Test4

        @Test1 class Custom(@Test2 param: String) {
            @Test3 val property = ""
            @Test4 fun function() {}
        }
    "#, 0);
    count_case!(does_not_report_imported_enum_class_2809, "", r#"
        package com.example

        import com.example.C.E.E1

        class C {
            fun test() {
                println(E1)
            }

            private enum class E {
                E1,
                E2,
                E3
            }
        }
    "#, 0);
    #[test]
    fn should_report_not_imported_enum_class_2809_2816() {
        let code = r#"
            package com.example

            import com.example.C.EFG.EFG1

            class C {
                fun test() {
                    println(EFG1)
                }

                private enum class E {
                    E1
                }

                private enum class EFG {
                    EFG1
                }
            }
        "#;
        assert_eq!(locations(code), vec![(10, 5)]);
    }
    count_case!(should_not_report_when_callable_ref_for_constructor_is_used, "", "private class A\nprivate val listOfConstructors = listOf(::A)", 0);
    count_case!(should_not_report_when_callable_ref_for_inner_private_class_constructor_is_used_with_parent_name, "", r#"
        class Parent {
            private class Foo
            private val list = listOf(Parent::Foo)
        }
    "#, 0);
    count_case!(should_not_report_callable_ref_for_inner_private_child_class_constructor_is_used_with_parent_private_class_name, "", r#"
        class Parent {
            private class Foo {
                private class Bar
                private val list = listOf(Foo::Bar)
            }
        }
    "#, 0);
    count_case!(should_not_report_when_callable_ref_for_inner_private_class_constructor_is_used_without_parent_name, "", r#"
        class Parent {
            private class Foo
            private val list = listOf(::Foo)
        }
    "#, 0);
    count_case!(should_not_report_when_callable_ref_for_inner_private_class_secondary_constructor_is_used, "", r#"
        class Parent {
            private class Foo {
                constructor(a: Int)
            }
            private val list = listOf(1).map(::Foo)
        }
    "#, 0);
}
