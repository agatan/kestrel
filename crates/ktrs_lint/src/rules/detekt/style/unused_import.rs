//! Port of detekt UnusedImport (detekt contributors, Apache-2.0), v2.0.0-alpha.6.
//! Modified: translated to Rust.
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::{kind::SyntaxKind::*, NodeId};
use std::collections::HashSet;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnusedImport",
            rule_set: "style",
            description: "Unused Imports are dead code and should be removed.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(UnusedImport {
                meta: m.clone(),
                additional: c.str_list_or("additionalOperatorSet", &[]),
            })
        },
    }
}
struct UnusedImport {
    meta: RuleMeta,
    additional: Vec<String>,
}
impl Rule for UnusedImport {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut names = HashSet::new();
        let mut static_names = HashSet::new();
        let mut unresolved = HashSet::new();
        let mut fq_names = HashSet::new();
        let mut docs = HashSet::new();
        let links = regex::Regex::new(r"\[([^]]+)](?:[^\[]|$)").expect("valid KDoc link pattern");
        let tags = regex::Regex::new(r"(?m)^\s*\*?\s*@(see|throws|exception)\s+(\S+)")
            .expect("valid KDoc block tag pattern");
        for n in t.descendants(NodeId::ROOT) {
            if t.kind(n) == DOC_COMMENT {
                let text = t.node_text(n);
                for link in links.captures_iter(text) {
                    let parts = link[1].split('.').collect::<Vec<_>>();
                    docs.insert(parts[0].to_owned());
                    docs.insert(parts.last().unwrap().to_string());
                }
                for tag in tags.captures_iter(text) {
                    docs.insert(tag[2].split('.').next().unwrap().to_owned());
                }
            }
            // `KtReferenceExpression`s: simple names and infix operation references (`a op b`).
            let is_reference = t.kind(n) == REFERENCE_EXPRESSION
                || (t.kind(n) == OPERATION_REFERENCE && t.children(n).any(|c| t.kind(c) == IDENTIFIER));
            if !is_reference
                || t.children(n).any(|c| t.kind(c) == REFERENCE_EXPRESSION)
                || t.ancestors(n)
                    .any(|p| matches!(t.kind(p), IMPORT_DIRECTIVE | PACKAGE_DIRECTIVE))
            {
                continue;
            }
            let text = t.node_text(n).trim_matches('`').to_owned();
            let dot_receiver = t.parent(n).is_some_and(|p| {
                t.kind(p) == DOT_QUALIFIED_EXPRESSION && t.receiver_expression(p) == Some(n)
            });
            if dot_receiver {
                static_names.insert(text);
                continue;
            }
            names.insert(text.clone());
            // A type reference resolves to the type alias it names (the Analysis API's
            // `KaTypeAliasSymbol`), whose expansion is another classifier.
            let user_type = t.parent(n).filter(|p| t.kind(*p) == USER_TYPE);
            // The qualifiers of a nested type (`Outer.Nested`) are user types inside it.
            let qualifier_depth = user_type.map_or(0, |ut| t.ancestors(ut).take_while(|p| t.kind(*p) == USER_TYPE).count());
            let type_ref = user_type.and_then(|ut| t.ancestors(ut).find(|p| t.kind(*p) == TYPE_REFERENCE)).and_then(|tr| sem.type_reference(tr));
            let mut found = Vec::new();
            if qualifier_depth > 0 {
                // `Outer` in `Outer.Nested`: the class `qualifier_depth` levels out of the type's.
                if let Some(fq) = type_ref.and_then(|ty| ty.fq_name()) {
                    let parts: Vec<&str> = fq.split('.').collect();
                    if parts.len() > qualifier_depth {
                        found.push(parts[..parts.len() - qualifier_depth].join("."));
                    }
                }
            } else if let Some(alias) = type_ref.and_then(|ty| ty.abbreviation()) {
                // `fq_name` looks through the alias; its rendering names it (`a.Alias<T>?`).
                let rendered = alias.render();
                found.push(rendered.split('<').next().unwrap_or_default().trim_end_matches(['?', '!']).to_owned());
            }
            let symbol = sem.reference(n).or_else(|| if qualifier_depth == 0 { type_ref.and_then(|ty| ty.class_symbol()) } else { None });
            // `fqNamesForImport`; a reference without any (unresolved, local, constructor: no
            // `callableId`) matches imports by its text.
            if let Some(s) = symbol {
                let i = s.info();
                if i.modifiers.is_companion {
                    found.extend(i.containing_class);
                } else if !i.is_local && i.kind != ktrs_semantic::SymbolKind::Constructor {
                    if let Some(class) = &i.containing_class {
                        found.push(format!("{class}.Companion.{}", i.name));
                    }
                    found.push(i.fq_name.clone());
                }
            }
            if found.is_empty() {
                unresolved.insert(text);
            }
            fq_names.extend(found);
        }
        let package = t.package_name();
        for &d in ctx.nodes(IMPORT_DIRECTIVE) {
            let Some(path) = t
                .children(d)
                .find(|n| matches!(t.kind(*n), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION))
            else {
                continue;
            };
            if t.children(d).any(|n| t.kind(n) == MUL) {
                continue;
            }
            let fq = t
                .node_text(path)
                .split('.')
                .map(|p| p.trim().trim_matches('`'))
                .collect::<Vec<_>>()
                .join(".");
            let alias = t
                .first_child_of_kind(d, IMPORT_ALIAS)
                .and_then(|a| t.first_child_of_kind(a, IDENTIFIER))
                .map(|n| t.node_text(n).trim_matches('`'));
            // `importPath.importedName`: the alias when there is one.
            let Some(identifier) = alias.or_else(|| fq.rsplit('.').next()) else {
                continue;
            };
            if OPERATORS.contains(&identifier)
                || self.additional.iter().any(|n| n == identifier)
                || identifier
                    .strip_prefix("component")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            let same_package =
                alias.is_none() && fq.rsplit_once('.').map_or("", |(p, _)| p) == package;
            let used = alias.is_some_and(|a| names.contains(a) || docs.contains(a))
                || docs.contains(identifier)
                || static_names.contains(identifier)
                || fq_names.contains(&fq)
                || unresolved.contains(identifier);
            if same_package || !used {
                ctx.report(d, format!("The import '{fq}' is unused."));
            }
        }
    }
}
const OPERATORS: &[&str] = &[
    "unaryPlus",
    "unaryMinus",
    "not",
    "inc",
    "dec",
    "plus",
    "minus",
    "times",
    "div",
    "mod",
    "rangeTo",
    "rangeUntil",
    "contains",
    "get",
    "set",
    "invoke",
    "plusAssign",
    "minusAssign",
    "timesAssign",
    "divAssign",
    "modAssign",
    "equals",
    "compareTo",
    "iterator",
    "getValue",
    "setValue",
    "provideDelegate",
];
#[cfg(test)]
mod tests {
    macro_rules! files_case {
        ($name:ident,$cfg:expr,$code:expr,[$($extra:expr),*],$n:expr) => {
            #[test] fn $name() {
                let code=crate::rules::detekt::test_util::trim_indent($code);
                let extra=[$(crate::rules::detekt::test_util::trim_indent($extra)),*];
                let refs=extra.iter().map(String::as_str).collect::<Vec<_>>();
                let Some(issues)=crate::rules::detekt::test_util::lint_typed_files(super::provider(),$cfg,&code,&refs) else { return };
                assert_eq!(issues.len(),$n,"{:?}",crate::rules::detekt::test_util::messages(&issues));
            }
        }
    }
    files_case!(
        case_1_does_not_report_infix_operators,
        "",
        r###"import tasks.success

fun task(f: () -> Unit) = 1

fun main() {
    task {
    } success {
    }
}"###,
        [r###"package tasks

infix fun Int.success(f: () -> Unit) {}"###],
        0
    );
    files_case!(
        case_2_does_not_report_range_operators,
        "",
        r###"import java.time.Month
import ranges.rangeTo
import ranges.rangeUntil

fun main() {
    LocalDate.of(2024, Month.MARCH, 27)..LocalDate.of(2024, Month.MARCH, 27)
    LocalDate.of(2024, Month.MARCH, 27)..<LocalDate.of(2024, Month.MARCH, 27)
}"###,
        [r###"package ranges

operator fun LocalDate.rangeTo(that: LocalDate) = TODO()
operator fun LocalDate.rangeUntil(that: LocalDate) = TODO()"###],
        0
    );
    files_case!(
        case_3_does_not_report_equals_operators_in_kotlin_dsl,
        "additionalOperatorSet: [assign]",
        r###"import org.gradle.api.Project
import org.gradle.kotlin.dsl.assign
import org.gradle.kotlin.dsl.configure
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinJvmProjectExtension

fun Project.configureKotlinJvm() {
    this.extensions.configure<KotlinJvmProjectExtension> {
        compilerOptions {
            jvmTarget = JvmTarget.JVM_17
        }
    }
}"###,
        [],
        0
    );
    files_case!(
        case_4_report_equals_operators_in_kotlin_dsl,
        "",
        r###"import org.gradle.api.Project
import org.gradle.kotlin.dsl.assign
import org.gradle.kotlin.dsl.configure
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinJvmProjectExtension

fun Project.configureKotlinJvm() {
    this.extensions.configure<KotlinJvmProjectExtension> {
        compilerOptions {
            jvmTarget = JvmTarget.JVM_17
        }
    }
}"###,
        [],
        1
    );
    files_case!(
        case_5_does_not_report_imports_in_documentation,
        "",
        r###"import tasks.success
import tasks.failure
import tasks.undefined

fun task(f: () -> Unit) = 1

/**
 *  Reference to [failure]
 */
class Test {
    /** Reference to [undefined]*/
    fun main() {
        task {
        } success {
        }
    }
}"###,
        [r###"package tasks

infix fun Int.success(f: () -> Unit) {}
infix fun Int.failure(f: () -> Unit) {}
infix fun Int.undefined(f: () -> Unit) {}"###],
        0
    );
    files_case!(
        case_6_should_ignore_import_for_link,
        "",
        r###"import tasks.success
import tasks.failure
import tasks.undefined

fun task(f: () -> Unit) = 1

/**
 * Reference [undefined][failure]
 */
fun main() {
    task {
    } success {
    }
}"###,
        [r###"package tasks

infix fun Int.success(f: () -> Unit) {}
infix fun Int.failure(f: () -> Unit) {}
infix fun Int.undefined(f: () -> Unit) {}"###],
        1
    );
    files_case!(
        case_7_reports_imports_from_the_current_package,
        "",
        r###"package test
import test.SomeClass

val a: SomeClass? = null"###,
        [r###"package test

class SomeClass"###],
        1
    );
    files_case!(
        case_8_does_not_report_kdoc_references_with_method_calls,
        "",
        r###"package com.example

import android.text.TextWatcher

class Test {
    /**
     * [TextWatcher.beforeTextChanged]
     */
    fun test() {
        TODO()
    }
}"###,
        [r###"package android.text

class TextWatcher {
    fun beforeTextChanged() {}
}"###],
        0
    );
    files_case!(
        case_9_does_not_report_kdoc_references_with_companion_method_calls,
        "",
        r###"package com.example

import android.text.TextWatcher.beforeTextChanged

class Test {
    /**
     * [beforeTextChanged]
     */
    fun test() {
        TODO()
    }
}"###,
        [r###"package android.text

object TextWatcher {
    fun beforeTextChanged() {}
}"###],
        0
    );
    files_case!(
        case_10_does_not_report_kdoc_references_with_extension_method_calls,
        "",
        r###"package com.example

import android.text.TextWatcher
import android.text.beforeTextChanged

class TestClass {
    /**
     * [TextWatcher.beforeTextChanged]
     */
    fun test() {
        TODO()
    }
}"###,
        [
            r###"package android.text

class TextWatcher"###,
            r###"package android.text

fun TextWatcher.beforeTextChanged() {}"###
        ],
        0
    );
    files_case!(
        case_11_does_report_imported_extension_method_which_is_not_used,
        "",
        r###"package com.example

import android.text.TextWatcher
import android.text.beforeTextChanged
import android.text.afterTextChanged

class TestClass {
    /**
     * [TextWatcher.beforeTextChanged]
     */
    fun test() {
        TODO()
    }
}"###,
        [
            r###"package android.text

class TextWatcher"###,
            r###"package android.text

fun TextWatcher.beforeTextChanged() {}
fun TextWatcher.afterTextChanged() {}"###
        ],
        1
    );
    files_case!(
        case_12_reports_imports_with_different_cases,
        "",
        r###"import p.a
import p.B6 // positive
import p.B as B12 // positive
import p2.B as B2
import p.C
import escaped.`when`
import escaped.`foo` // positive
import p.D

/** reference to [D] */
fun main() {
    println(a())
    C.call()
    fn(B2.NAME)
    `when`()
}

fun fn(s: String) {}"###,
        [
            r###"package p

fun a() {}
class B6
class B
object C {
    fun call() {}
}
class D"###,
            r###"package p2

object B {
    const val NAME = ""
}"###,
            r###"package escaped

fun `when`() {}
fun `foo`() {}"###
        ],
        3
    );
    files_case!(
        case_13_does_not_report_imports_in_same_package_when_inner,
        "",
        r###"package test

import test.Outer.Inner

open class Something<T>

class Foo : Something<Inner>()"###,
        [r###"package test

class Outer {
    class Inner
}"###],
        0
    );
    files_case!(
        case_14_does_not_report_kdoc_see_annotation_linking_to_class,
        "",
        r###"import tasks.success

/**
 * Do something.
 * @see success
 */
fun doSomething()"###,
        [r###"package tasks

fun success() {}"###],
        0
    );
    files_case!(
        case_15_does_not_report_kdoc_see_annotation_linking_to_class_with_description,
        "",
        r###"import tasks.success

/**
 * Do something.
 * @see success something
 */
fun doSomething() {}"###,
        [r###"package tasks

fun success() {}"###],
        0
    );
    files_case!(
        case_16_reports_kdoc_see_annotation_that_does_not_link_to_class,
        "",
        r###"import tasks.success

/**
 * Do something.
 * @see something
 */
fun doSomething() {}"###,
        [r###"package tasks

fun success() {}"###],
        1
    );
    files_case!(
        case_17_reports_kdoc_see_annotation_that_links_after_description,
        "",
        r###"import tasks.success

/**
 * Do something.
 * @see something success
 */
fun doSomething() {}"###,
        [r###"package tasks

fun success() {}"###],
        1
    );
    files_case!(
        case_18_does_not_report_imports_in_kdoc,
        "",
        r###"import tasks.success   // here
import tasks.undefined // and here

/**
 * Do something.
 * @throws success when ...
 * @exception success when ...
 * @see undefined
 * @sample success when ...
 */
fun doSomething() {}"###,
        [r###"package tasks

fun success() {}
fun undefined() {}"###],
        0
    );
    files_case!(
        case_19_should_not_report_import_alias_as_unused_when_the_alias_is_used,
        "",
        r###"import test.forEach as foreach
fun foo() = listOf().iterator().foreach {}"###,
        [r###"package test
fun Iterator<Int>.forEach(f: () -> Unit) {}"###],
        0
    );
    files_case!(
        case_20_should_not_report_used_alias_even_when_import_is_from_same_package,
        "",
        r###"package com.example

import com.example.foo as myFoo // from same package but with alias, check alias usage
import com.example.other.foo as otherFoo // not from package with used alias

fun f(): Boolean {
    return myFoo() == otherFoo()
}"###,
        [
            r###"package com.example
fun foo() = 1"###,
            r###"package com.example.other
fun foo() = 1"###
        ],
        0
    );
    files_case!(
        case_21_should_not_report_import_of_providedelegate_operator_overload_1608,
        "",
        r###"import org.gradle.kotlin.dsl.Foo
import org.gradle.kotlin.dsl.provideDelegate // this line specifically should not be reported

class DumpVersionProperties {
    private val dumpVersionProperties by Foo()
}"###,
        [r###"package org.gradle.kotlin.dsl

import kotlin.reflect.KProperty

class Foo

operator fun <T> Foo.provideDelegate(
    thisRef: T,
    prop: KProperty<*>
) = lazy { "" }"###],
        0
    );
    files_case!(
        case_22_should_not_report_import_of_componentn_operator,
        "",
        r###"import com.example.MyClass.component1
import com.example.MyClass.component2
import com.example.MyClass.component543

fun test() {
    val (a, b) = MyClass(1, 2)
}"###,
        [r###"package com.example
data class MyClass(val a: Int, val b: Int)"###],
        0
    );
    files_case!(
        case_23_should_report_import_of_identifiers_with_component_in_the_name,
        "",
        r###"import com.example.TestComponent
import com.example.component1.Unused
import com.example.components
import com.example.component1AndSomethingElse

fun test() {
    println("Testing")
}"###,
        [
            r###"package com.example
class TestComponent
fun components() {}
fun component1AndSomethingElse() {}"###,
            r###"package com.example.component1
class Unused"###
        ],
        4
    );
    files_case!(
        case_24_reports_when_same_name_identifiers_are_imported_and_used,
        "",
        r###"import foo.test
import bar.test
fun main() {
    test(1)
}"###,
        [
            r###"package foo
fun test(i: Int) {}"###,
            r###"package bar
fun test(s: String) {}"###
        ],
        1
    );
    files_case!(
        case_25_does_not_report_when_used_as_a_type,
        "",
        r###"import java.util.HashMap

fun doesNothing(thing: HashMap<String, String>) {
}"###,
        [],
        0
    );
    files_case!(
        case_26_reports_unused_import_when_type_parameter_symbol_is_present,
        "",
        r###"import x.y.z.Foo

fun <T> id(value: T): T = value

fun test() {
    val value = id("text")
    println(value)
}"###,
        [r###"package x.y.z

class Foo"###],
        1
    );
    files_case!(
        case_27_does_not_report_when_used_in_a_class_literal_expression,
        "",
        r###"import java.util.HashMap
import kotlin.reflect.KClass

annotation class Ann(val value: KClass<*>)

@Ann(HashMap::class)
fun foo() {}"###,
        [],
        0
    );
    files_case!(
        case_28_does_not_report_when_used_as_a_constructor_call,
        "",
        r###"import x.y.z.Foo

val foo = Foo()"###,
        [r###"package x.y.z

class Foo"###],
        0
    );
    files_case!(
        case_29_does_not_report_when_used_as_a_annotation,
        "",
        r###"import x.y.z.Ann

@Ann
fun foo() {}"###,
        [r###"package x.y.z

annotation class Ann"###],
        0
    );
    files_case!(
        case_30_does_not_report_companion_object,
        "",
        r###"import x.y.z.Foo

val x = Foo"###,
        [r###"package x.y.z

class Foo {
    companion object
}"###],
        0
    );
    files_case!(
        case_31_does_not_report_companion_object_that_calls_function,
        "",
        r###"import x.y.z.Foo

val x = Foo.create()"###,
        [r###"package x.y.z

class Foo {
    companion object {
        fun create(): Foo = Foo()
    }
}"###],
        0
    );
    files_case!(
        case_32_does_not_report_companion_object_that_references_variable,
        "",
        r###"import x.y.z.Foo

val x = Foo.BAR"###,
        [r###"package x.y.z

class Foo {
    companion object {
        const val BAR = 1
    }
}"###],
        0
    );
    files_case!(
        case_33_does_not_report_companion_object_member_extension_property_import,
        "",
        r###"package x.y.z.handler

import x.y.z.Input
import x.y.z.Foo.Companion.isDisabled
import x.y.z.Foo.Companion.isEnabled

fun handle(input: Input) = input.isEnabled || input.isDisabled"###,
        [r###"package x.y.z

data class Input(val value: Int)

open class Foo {
    companion object : Foo()

    val Input.isEnabled: Boolean get() = value > 0
    val Input.isDisabled: Boolean get() = value <= 0
}"###],
        0
    );
    files_case!(
        case_34_does_not_report_named_companion_object_8989,
        "",
        r###"import x.y.z.Foo

fun main() {
    println(Foo)
}"###,
        [r###"package x.y.z

class Foo {
    companion object Key
}"###],
        0
    );
    files_case!(
        case_35_does_not_report_static_import,
        "",
        r###"import x.y.z.FetchType

val x = FetchType.LAZY"###,
        [r###"package x.y.z

enum class FetchType {
    LAZY
}"###],
        0
    );
    files_case!(
        case_36_does_not_report_annotations_used_as_attributes_3246,
        "",
        r###"import x.y.z.AnnotationA
import x.y.z.AnnotationB

class SomeClass {
    @AnnotationB(attribute = AnnotationA())
    val someProp: Int = 42
}"###,
        [r###"package x.y.z

annotation class AnnotationA
annotation class AnnotationB(val attribute: AnnotationA)"###],
        0
    );
    files_case!(
        case_37_does_not_report_unused_import_for_import_used_in_kdoc_4815,
        "",
        r###"import x.y.z.SomeClass

class MyView

/**
 * Style for [MyView]
 * Blablabla
 *
 * @property someVal Someval for [SomeClass]
 */
 data class StyleClass(val someVal: String)"###,
        [r###"package x.y.z

class SomeClass"###],
        0
    );
    files_case!(
        case_38_does_not_report_imports_which_detekt_cannot_resolve_but_have_string_matches,
        "",
        r###"import x.y.z.foo
import x.y.z.Bar

fun test() {
    foo()
    foo("", 123)
    foo

    Bar().baz()
}"###,
        [],
        0
    );
    files_case!(
        case_39_reports_imports_which_detekt_cannot_resolve_and_do_not_have_string_matches,
        "",
        r###"import x.y.z.foo
import x.y.z.Bar

fun test() {
    2 + 3
}"###,
        [],
        2
    );
    files_case!(
        case_40_does_not_report_used_inline_val_import,
        "",
        r###"import additional.myVal

fun main() {
    println(myVal)
}"###,
        [r###"package additional

inline val myVal get() = 1"###],
        0
    );
    files_case!(
        case_41_does_not_report_anything_for_files_without_imports,
        "",
        r###"fun main() {
    println("hello")
}"###,
        [],
        0
    );
    files_case!(
        case_42_ignores_wildcard_imports,
        "",
        r###"import additional.*

fun test() {
    println("unused wildcard import is ignored by this rule")
}"###,
        [r###"package additional

class Something"###],
        0
    );
    files_case!(
        does_not_report_an_imported_type_alias_used_as_a_type,
        "",
        r###"package b

import a.PathFilter

class C(val filter: PathFilter)"###,
        [r###"package a

typealias PathFilter = (String) -> Boolean"###],
        0
    );
    files_case!(
        does_not_report_a_class_used_as_the_qualifier_of_a_nested_supertype,
        "",
        r###"package b

import a.Outer

class C : Outer.Nested()"###,
        [r###"package a

class Outer {
    open class Nested
}"###],
        0
    );
    files_case!(
        case_43_does_report_only_for_function_when_import_is_used_based_on_type_8120,
        "",
        r###"import java.nio.file.Path // this import is used
import kotlin.io.path.Path // this one is not

typealias Foo = Path"###,
        [],
        1
    );
    files_case!(
        does_not_report_an_imported_type_alias_used_as_an_annotation,
        "",
        r###"package b

import a.Alias

@Alias
class C"###,
        [r###"package a

annotation class Real

typealias Alias = Real"###],
        0
    );
}

