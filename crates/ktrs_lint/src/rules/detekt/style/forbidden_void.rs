//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/ForbiddenVoid.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta { id: "ForbiddenVoid", rule_set: "style", description: "`Unit` should be used instead of `Void`.", active_by_default: true, requires_types: true, autocorrect: false },
        create: |meta, config: &Config| {
            Box::new(ForbiddenVoid {
                meta: meta.clone(),
                ignore_overridden: config.bool_or("ignoreOverridden", false),
                ignore_usage_in_generics: config.bool_or("ignoreUsageInGenerics", false),
            })
        },
    }
}

struct ForbiddenVoid {
    meta: RuleMeta,
    ignore_overridden: bool,
    ignore_usage_in_generics: bool,
}

impl Rule for ForbiddenVoid {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &r in ctx.nodes(TYPE_REFERENCE) {
            // `typeReference.type.symbol?.classId`.
            let Some(class) = sem.type_reference(r).and_then(|ty| ty.class_symbol()) else { continue };
            if class.fq_name() != "java.lang.Void" {
                continue;
            }
            if self.ignore_overridden && is_part_of_overridden_signature(t, r) {
                continue;
            }
            if self.ignore_usage_in_generics && t.strict_parent_of_kinds(r, &[TYPE_ARGUMENT_LIST]).is_some() {
                continue;
            }
            ctx.report(r, "'Void' should be replaced with 'Unit'.");
        }
    }
}

fn is_part_of_overridden_signature(t: &ktrs_syntax::SyntaxTree, r: ktrs_syntax::NodeId) -> bool {
    let function = t.strict_parent_of_kinds(r, &[FUN]);
    // `isPartOfReturnTypeOfFunction`: inside the function's return type reference.
    let in_return_type = function.and_then(|f| t.type_reference(f)).is_some_and(|tr| tr == r || t.descendants(tr).any(|d| d == r));
    let is_parameter_type = t.strict_parent_of_kinds(r, &[VALUE_PARAMETER]).is_some();
    (in_return_type || is_parameter_type) && function.is_some_and(|f| t.is_override(f))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/ForbiddenVoidSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(should_report_all_void_type_usage, "", r#"lateinit var c: () -> Void

fun method(param: Void) {
    val a: Void? = null
    val b: Void = null!!
}"#, 4);
    typed_case!(should_not_report_void_class_literal, "", r#"val clazz = java.lang.Void::class
val klass = Void::class"#, 0);
    typed_case!(does_not_report_when_functions_or_classes_are_called_void, "", r#"class Void {
    fun void() {}
    val void = "string"
}
enum class E {
    Void;
}
abstract class Test {
    fun myFun2(): E = E.Void
    abstract fun myFun(): Void
}"#, 0);
    typed_case!(should_not_report_void_in_overriding_function_declarations, "ignoreOverridden: true", r#"abstract class A {
    @Suppress("ForbiddenVoid")
    abstract fun method(param: Void) : Void
}

class B : A() {
    override fun method(param: Void) : Void {
        throw IllegalStateException()
    }
}"#, 0);
    typed_case!(should_not_report_void_in_overriding_function_declarations_with_parameterized_types, "ignoreOverridden: true", r#"class Foo<T> {}

abstract class A {
    @Suppress("ForbiddenVoid")
    abstract fun method(param: Foo<Void>) : Foo<Void>
}

class B : A() {
    override fun method(param: Foo<Void>) : Foo<Void> {
        throw IllegalStateException()
    }
}"#, 0);
    typed_case!(should_report_void_in_body_of_overriding_function_even, "ignoreOverridden: true", r#"abstract class A {
    abstract fun method(param: String)
}

class B : A() {
    override fun method(param: String) {
        val a: Void? = null
    }
}"#, 1);
    typed_case!(should_report_void_in_not_overridden_function_declarations, "ignoreOverridden: true", r#"fun method(param: Void) : Void {
    return param
}"#, 2);
    typed_case!(should_not_report_void_in_generic_type_declaration, "ignoreUsageInGenerics: true", r#"interface A<T>

class B {
    fun method(): A<Void>? = null
}

class C(private val b: B) {
    fun method() {
        val a: A<Void>? = b.method()
    }
}

class D : A<Void>"#, 0);
    typed_case!(should_not_report_void_in_nested_generic_type_definition, "ignoreUsageInGenerics: true", r#"interface A<T>
interface B<T>
class C : A<B<Void>>"#, 0);
    typed_case!(should_not_report_void_in_definition_with_multiple_generic_parameters, "ignoreUsageInGenerics: true", r#"val foo = mutableMapOf<Int, Void>()"#, 0);
    typed_case!(should_report_non_generic_void_type_usage, "ignoreUsageInGenerics: true", r#"lateinit var c: () -> Void

fun method(param: Void) {
    val a: Void? = null
    val b: Void = null!!
}"#, 4);
}
