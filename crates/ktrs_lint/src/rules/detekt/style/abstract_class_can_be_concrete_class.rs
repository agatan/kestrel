//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/AbstractClassCanBeConcreteClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_syntax::NodeId;

pub fn provider() -> crate::rule::RuleProvider {
    crate::rule::RuleProvider {
        meta: crate::rule::RuleMeta {
            id: "AbstractClassCanBeConcreteClass",
            rule_set: "style",
            description: "An abstract class is unnecessary. May be refactored to a concrete class.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| Box::new(AbstractClassCanBeConcreteClass { meta: meta.clone(), detekt1: super::abstract_class_can_be_interface::Detekt1::of(config) }),
    }
}

struct AbstractClassCanBeConcreteClass {
    meta: crate::rule::RuleMeta,
    /// detekt 1.x: `detekt1_verdict` of `style:UnnecessaryAbstractClass`.
    detekt1: Option<super::abstract_class_can_be_interface::Detekt1>,
}

const NO_ABSTRACT_MEMBER: &str = "An abstract class without an abstract member can be refactored to a concrete class.";

impl crate::rule::Rule for AbstractClassCanBeConcreteClass {
    fn meta(&self) -> &crate::rule::RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut crate::rule::FileContext<'_>) {
        use super::abstract_class_can_be_interface::{detekt1_verdict, Detekt1Verdict};
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        if let Some(d1) = &self.detekt1 {
            let excluder = AnnotationExcluder::new(t, &d1.exclude_annotated_classes);
            let found: Vec<NodeId> = ctx.nodes(CLASS).iter().copied().filter(|c| detekt1_verdict(t, sem, &excluder, *c) == Some(Detekt1Verdict::NoAbstractMember)).collect();
            for class in found {
                let n = t.node(t.name_identifier(class).expect("a verdict needs a name"));
                ctx.report_range(class, n.start, n.end, NO_ABSTRACT_MEMBER);
            }
            return;
        }
        for &class in ctx.nodes(CLASS) {
            let Some(name) = t.name_identifier(class) else { continue };
            if t.is_interface(class) || !t.is_abstract(class) {
                continue;
            }
            // `body.children.filterIsInstance<KtCallableDeclaration>()` + `val`/`var` constructor parameters.
            let mut members: Vec<NodeId> = t.class_body(class).map(|b| t.children(b).filter(|c| matches!(t.kind(*c), FUN | PROPERTY)).collect()).unwrap_or_default();
            let ctor_params = t.primary_constructor(class).map(|pc| t.value_parameters(pc)).unwrap_or_default();
            members.extend(ctor_params.iter().copied().filter(|p| t.has_val_or_var(*p)));
            let report = if !members.is_empty() {
                let has_abstract = members.iter().any(|m| t.is_abstract(*m));
                !has_abstract && !has_inherited_abstract_member(t, sem, class)
            } else {
                !ctor_params.is_empty()
            };
            if report {
                let n = t.node(name);
                ctx.report_range(class, n.start, n.end, NO_ABSTRACT_MEMBER);
            }
        }
    }
}

/// `hasInheritedMember()`: some member of the class's member scope is abstract.
fn has_inherited_abstract_member(t: &ktrs_syntax::SyntaxTree, sem: ktrs_semantic::Semantic<'_>, class: NodeId) -> bool {
    if t.super_type_list_entries(class).is_empty() {
        return false;
    }
    sem.declaration(class).is_some_and(|c| c.member_scope_callables().into_iter().any(|m| m.info().modality == ktrs_semantic::Modality::Abstract))
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/AbstractClassCanBeConcreteClassSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(does_not_report_an_abstract_class_with_no_concrete_member, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {
    abstract val i: Int
    abstract fun f()
    public abstract fun f2()
}"#, 0);
    typed_case!(case_1, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A"#, 0);
    typed_case!(case_2, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A()"#, 0);
    typed_case!(case_3, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {}"#, 0);
    typed_case!(case_4, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A() {}"#, 0);
    typed_case!(that_inherits_from_an_interface, "excludeAnnotatedClasses: ['Deprecated']", r#"interface A {
    val i: Int
}
abstract class B : A"#, 0);
    typed_case!(that_inherits_from_another_abstract_class, "excludeAnnotatedClasses: ['Deprecated']", r#"@Deprecated("We don't care about this first class")
abstract class A {
    abstract val i: Int
}
abstract class B : A()"#, 0);
    typed_case!(does_not_report_abstract_class_that_inherits_from_an_abstract_class_and_an_interface_in_that_order, "excludeAnnotatedClasses: ['Deprecated']", r#"interface I

@Deprecated("We don't care about this first class")
abstract class A {
    abstract val i: Int
}
abstract class B: A(), I"#, 0);
    typed_case!(does_not_report_abstract_class_that_inherits_from_an_interface_and_an_abstract_class_in_that_order, "excludeAnnotatedClasses: ['Deprecated']", r#"interface I

@Deprecated("We don't care about this first class")
abstract class A {
    abstract val i: Int
}
abstract class B: I, A()"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_concrete_members_derived_from_a_base_class, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {
    abstract fun f()
    val i: Int = 0
}

abstract class B : A() {
    abstract fun g()
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_internal_abstract_member, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {
    internal abstract fun f()
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_protected_abstract_member, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {
    protected abstract fun f()
}"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_abstract_class, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {
    val i: Int = 0
    fun f() {}
}"#, 1);
    typed_case!(does_not_report_no_abstract_members_in_nested_abstract_class_inside_a_concrete_class, "excludeAnnotatedClasses: ['Deprecated']", r#"class Outer {
    abstract class Inner {
        fun f() {}
    }
}"#, 1);
    typed_case!(does_not_report_no_abstract_members_in_nested_abstract_class_inside_an_interface, "excludeAnnotatedClasses: ['Deprecated']", r#"interface Inner {
    abstract class A {
        fun f() {}
    }
}"#, 1);
    typed_starts!(does_not_report_no_abstract_members_in_an_abstract_class_with_just_a_constructor, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A(val i: Int)"#, [(1, 16)]);
    typed_case!(does_not_report_no_abstract_members_in_an_abstract_class_with_a_body_and_a_constructor, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A(val i: Int) {}"#, 1);
    typed_starts!(does_not_report_no_abstract_members_in_an_abstract_class_with_just_a_constructor_parameter, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A(i: Int)"#, [(1, 16)]);
    typed_case!(does_not_report_an_abstract_class_with_no_abstract_member_derived_from_a_class_with_abstract_members, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class Base {
    abstract val i: Int
    abstract fun f()
    fun f1() {}
}

abstract class Sub : Base() {
    override val i: Int
        get() = 1

    override fun f() {}

    fun g() {}
}"#, 1);
    typed_messages!(reports_when_supertype_only_declares_abstract_nested_class_9155, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class Base {
    abstract class Nested
}

abstract class Derived : Base() {
    fun f() {}
}"#, ["An abstract class without an abstract member can be refactored to a concrete class."]);
    typed_case!(does_not_report_an_abstract_class_with_members_and_an_abstract_class_derived_from_it, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A {
    abstract val i: Int
    fun f() {}
}

abstract class B : A() {
    fun g() {}
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_constructor_and_an_abstract_class_derived_from_it, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A(val i: Int) {
    abstract fun f()
}

abstract class B : A(0) {
    fun g() {}
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_function_derived_from_an_interface, "excludeAnnotatedClasses: ['Deprecated']", r#"abstract class A : Interface {
    fun g() {}
}

interface Interface {
    fun f()
}"#, 0);
    typed_case!(does_not_report_abstract_classes_with_module_annotation, "excludeAnnotatedClasses: ['Deprecated']", r#"@Deprecated("test")
abstract class A {
    abstract fun f()
}

@kotlin.Deprecated("test")
abstract class B {
    abstract fun f()
}"#, 0);
    typed_case!(does_not_report_abstract_classes_with_properties_in_the_primary_constructor, "excludeAnnotatedClasses: ['Deprecated']", r#"interface I {
    fun test(): Int
}
abstract class Test(val x: Int) : I"#, 0);

}
