//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/MemberNameEqualsClassName.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const CLASS_MESSAGE: &str = "A member is named after the class. This might result in confusion. Either rename the member or change it to a constructor.";
const OBJECT_MESSAGE: &str = "A member is named after the object. This might result in confusion. Please rename the member.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MemberNameEqualsClassName",
            rule_set: "naming",
            description: "A member should not be given the same name as its parent class or object.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(MemberNameEqualsClassName { meta: meta.clone(), ignore_overridden: config.bool_or("ignoreOverridden", true) }),
    }
}

struct MemberNameEqualsClassName {
    meta: RuleMeta,
    ignore_overridden: bool,
}

impl MemberNameEqualsClassName {
    fn misnamed_members(&self, t: &SyntaxTree, class: NodeId, name: Option<&str>) -> Vec<NodeId> {
        let Some(body) = t.class_body(class) else { return Vec::new() };
        let Some(name) = name else { return Vec::new() };
        // `body.functions + body.properties`.
        let mut members: Vec<NodeId> = t.children(body).filter(|c| t.kind(*c) == FUN).collect();
        members.extend(t.children(body).filter(|c| t.kind(*c) == PROPERTY));
        members.retain(|m| !(self.ignore_overridden && t.is_override(*m)) && t.name(*m).is_some_and(|n| n.to_lowercase() == name.to_lowercase() || n.to_uppercase() == name.to_uppercase()));
        members
    }
}

impl Rule for MemberNameEqualsClassName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if t.is_interface(class) {
                continue;
            }
            let name = t.name(class);
            let mut found = self.misnamed_members(t, class, name);
            for companion in t.companion_objects(class) {
                for m in self.misnamed_members(t, companion, name) {
                    if !(t.kind(m) == FUN && is_factory_method(t, sem, m, class)) {
                        found.push(m);
                    }
                }
            }
            for m in found {
                ctx.report(m, CLASS_MESSAGE);
            }
        }
        for &object in ctx.nodes(OBJECT_DECLARATION) {
            if t.is_companion(object) {
                continue;
            }
            for m in self.misnamed_members(t, object, t.name(object)) {
                ctx.report(m, OBJECT_MESSAGE);
            }
        }
    }
}

fn is_factory_method(t: &SyntaxTree, sem: ktrs_semantic::Semantic<'_>, function: NodeId, class: NodeId) -> bool {
    if let Some(r) = t.type_reference(function) {
        let ref_name = t.type_element(r).filter(|e| t.kind(*e) == USER_TYPE).and_then(|e| t.user_type_referenced_name(e)).unwrap_or_else(|| t.node_text(r));
        return Some(ref_name) == t.name(class);
    }
    if t.body_expression(function).is_some_and(|b| t.kind(b) == BLOCK) {
        return false;
    }
    // `klass.symbol == function.returnType.symbol`.
    let class_symbol = sem.declaration(class);
    let returned = sem.declaration(function).and_then(|f| f.return_type()).and_then(|ty| ty.class_symbol());
    class_symbol.is_some() && class_symbol == returned
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/MemberNameEqualsClassNameSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_a_nested_function_with_the_same_name_as_the_class, "", r#"class MethodNameNotEqualsClassName {
    fun nestedFunction() {
        fun MethodNameNotEqualsClassName() {}
    }
}"#, 0);
    typed_case!(does_not_report_a_function_with_same_name_in_nested_class, "", r#"class MethodNameNotEqualsClassName {
    class NestedNameEqualsTopClassName {
        fun MethodNameNotEqualsClassName() {}
    }
}"#, 0);
    typed_case!(does_not_report_a_function_with_the_same_name_as_a_companion_object, "", r#"class StaticMethodNameEqualsObjectName {
    companion object A {
        fun A() {}
    }
}"#, 0);
    typed_case!(reports_a_method_which_is_named_after_the_class, "", r#"class MethodNameEqualsClassName {
    fun methodNameEqualsClassName() {}
}"#, 1);
    typed_case!(reports_a_method_which_is_named_after_the_object, "", r#"object MethodNameEqualsObjectName {
    fun MethodNameEqualsObjectName() {}
}"#, 1);
    typed_case!(reports_a_property_which_is_named_after_the_class, "", r#"class PropertyNameEqualsClassName {
    val propertyNameEqualsClassName = 0
}"#, 1);
    typed_case!(reports_a_property_which_is_named_after_the_object, "", r#"object PropertyNameEqualsObjectName {
    val propertyNameEqualsObjectName = 0
}"#, 1);
    typed_case!(reports_a_companion_object_function_which_is_named_after_the_class, "", r#"class StaticMethodNameEqualsClassName {
    companion object {
        fun StaticMethodNameEqualsClassName() {}
    }
}"#, 1);
    typed_case!(reports_a_method_which_is_named_after_the_class_even_when_it_s_inside_another_one, "", r#"class MethodNameContainer {
    class MethodNameEqualsNestedClassName {
        fun MethodNameEqualsNestedClassName() {}
    }
}"#, 1);
    typed_case!(doesn_t_report_overridden_methods_which_are_named_after_the_class, "", r#"class AbstractMethodNameEqualsClassName : BaseClassForMethodNameEqualsClassName() {
    override fun AbstractMethodNameEqualsClassName() {}
}
abstract class BaseClassForMethodNameEqualsClassName {
    abstract fun AbstractMethodNameEqualsClassName()
}"#, 0);
    typed_case!(doesn_t_report_an_methods_which_are_named_after_the_interface, "", r#"interface MethodNameEqualsInterfaceName {
    fun MethodNameEqualsInterfaceName() {}
}"#, 0);
    typed_case!(reports_overridden_methods_which_are_named_after_the_class_if_they_are_not_ignored, "ignoreOverridden: false", r#"class AbstractMethodNameEqualsClassName : BaseClassForMethodNameEqualsClassName() {
    override fun AbstractMethodNameEqualsClassName() {}
}
abstract class BaseClassForMethodNameEqualsClassName {
    abstract fun AbstractMethodNameEqualsClassName()
}"#, 1);
    typed_case!(doesn_t_report_overridden_properties_which_are_named_after_the_class, "", r#"class AbstractMethodNameEqualsClassName : BaseClassForMethodNameEqualsClassName() {
    override val AbstractMethodNameEqualsClassName = ""
}
abstract class BaseClassForMethodNameEqualsClassName {
    abstract val AbstractMethodNameEqualsClassName: String
}"#, 0);
    typed_case!(reports_overridden_properties_which_are_named_after_the_class_if_they_are_not_ignored, "ignoreOverridden: false", r#"class AbstractMethodNameEqualsClassName : BaseClassForMethodNameEqualsClassName() {
    override val AbstractMethodNameEqualsClassName = ""
}
abstract class BaseClassForMethodNameEqualsClassName {
    abstract val AbstractMethodNameEqualsClassName: String
}"#, 1);
    typed_case!(reports_a_function_which_has_no_return_type, "", r#"class WrongFactoryClass1 {

    companion object {
        fun wrongFactoryClass1() {}
    }
}"#, 1);
    typed_case!(reports_a_function_which_has_the_wrong_return_type, "", r#"class WrongFactoryClass2 {

    companion object {
        fun wrongFactoryClass2(): Int {
            return 0
        }
    }
}"#, 1);
    typed_case!(reports_a_body_less_function_which_has_the_wrong_return_type, "", r#"class WrongFactoryClass3 {

    companion object {
        fun wrongFactoryClass3() = 0
    }
}"#, 1);
    typed_case!(doesn_t_report_a_factory_function, "", r#"open class A {
    companion object {
        fun a(condition: Boolean): A {
            return if (condition) B() else C()
        }
    }
}

class B: A()

class C: A()"#, 0);
    typed_case!(doesn_t_report_a_generic_factory_function, "", r#"data class GenericClass<T>(val wrapped: T) {
    companion object {
        fun <T> genericClass(wrapped: T): GenericClass<T> {
            return GenericClass(wrapped)
        }
        fun genericClass(): GenericClass<String> {
            return GenericClass("wrapped")
        }
    }
}"#, 0);
    typed_case!(doesn_t_report_a_body_less_factory_function, "", r#"open class A {
  companion object {
    fun a(condition: Boolean) = if (condition) B() else C()
  }
}

class B: A()

class C: A()"#, 0);
}
