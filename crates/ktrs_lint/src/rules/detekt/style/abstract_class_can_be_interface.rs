//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/AbstractClassCanBeInterface.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use ktrs_semantic::{Modality, Semantic};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const NO_CONCRETE_MEMBER: &str = "An abstract class without a concrete member can be refactored to an interface.";
const SEALED_NO_CONCRETE_MEMBER: &str = "A sealed class without a concrete member can be refactored to a sealed interface.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AbstractClassCanBeInterface",
            rule_set: "style",
            description: "An abstract class is unnecessary. May be refactored to an interface.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(AbstractClassCanBeInterface { meta: meta.clone(), ignore_sealed_classes: config.bool_or("ignoreSealedClasses", false), detekt1: Detekt1::of(config) })
        },
    }
}

struct AbstractClassCanBeInterface {
    meta: RuleMeta,
    ignore_sealed_classes: bool,
    /// detekt 1.x: [`detekt1_verdict`] of `style:UnnecessaryAbstractClass`.
    detekt1: Option<Detekt1>,
}

impl Rule for AbstractClassCanBeInterface {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut found = Vec::new();
        if let Some(d1) = &self.detekt1 {
            let excluder = AnnotationExcluder::new(t, &d1.exclude_annotated_classes);
            for &class in ctx.nodes(CLASS) {
                if detekt1_verdict(t, sem, &excluder, class) == Some(Detekt1Verdict::NoConcreteMember) {
                    found.push((class, t.name_identifier(class).expect("a verdict needs a name"), NO_CONCRETE_MEMBER));
                }
            }
        }
        for &class in ctx.nodes(CLASS) {
            if self.detekt1.is_some() {
                break;
            }
            let Some(name) = t.name_identifier(class) else { continue };
            let should_check = if t.is_interface(class) || is_local_class(t, class) {
                false
            } else if t.is_sealed(class) {
                !self.ignore_sealed_classes
            } else {
                t.is_abstract(class)
            };
            if !should_check {
                continue;
            }
            let message = if t.is_sealed(class) { SEALED_NO_CONCRETE_MEMBER } else { NO_CONCRETE_MEMBER };
            let members = members(t, class);
            if is_any_parent_class(sem, class) {
                continue;
            }
            let report = if !members.is_empty() {
                check_members(t, sem, class, &members)
            } else {
                !(has_constructor_parameter(t, class) || contains_internal_class(t, class))
            };
            if report {
                found.push((class, name, message));
            }
        }
        for (class, name, message) in found {
            let n = t.node(name);
            ctx.report_range(class, n.start, n.end, message);
        }
    }
}

/// `KtClass.isLocal`.
fn is_local_class(t: &SyntaxTree, class: NodeId) -> bool {
    std::iter::successors(t.parent(class), |x| t.parent(*x)).any(|x| matches!(t.kind(x), BLOCK | FUN | FUNCTION_LITERAL | PROPERTY_ACCESSOR | CLASS_INITIALIZER | SECONDARY_CONSTRUCTOR) || (t.kind(x) == PROPERTY && t.is_local(x)))
}

fn members(t: &SyntaxTree, class: NodeId) -> Vec<NodeId> {
    let mut m: Vec<NodeId> = t.class_body(class).map(|b| t.children(b).filter(|c| matches!(t.kind(*c), FUN | PROPERTY)).collect()).unwrap_or_default();
    m.extend(t.primary_constructor(class).map(|pc| t.value_parameters(pc)).unwrap_or_default().into_iter().filter(|p| t.has_val_or_var(*p)));
    m
}

fn has_constructor_parameter(t: &SyntaxTree, class: NodeId) -> bool {
    t.primary_constructor(class).is_some_and(|pc| !t.value_parameters(pc).is_empty())
}

fn contains_internal_class(t: &SyntaxTree, class: NodeId) -> bool {
    t.class_body(class).is_some_and(|b| t.children(b).any(|c| t.kind(c) == CLASS && t.is_internal(c)))
}

fn has_inherited_member(t: &SyntaxTree, sem: Semantic<'_>, class: NodeId, is_abstract: bool) -> bool {
    if t.super_type_list_entries(class).is_empty() {
        return false;
    }
    sem.declaration(class).is_some_and(|c| c.member_scope_callables().into_iter().any(|m| (m.info().modality == Modality::Abstract) == is_abstract))
}

fn is_any_parent_class(sem: Semantic<'_>, class: NodeId) -> bool {
    sem.declaration(class).is_some_and(|c| c.supertypes().into_iter().any(|s| !s.is_any() && s.class_symbol().is_some_and(|k| k.kind() == ktrs_semantic::SymbolKind::Class)))
}

/// `hasConstOrNoBackingField()`.
fn has_const_or_no_backing_field(t: &SyntaxTree, sem: Semantic<'_>, member: NodeId) -> bool {
    let initializer = if t.kind(member) == PROPERTY { t.initializer(member) } else { None };
    match initializer {
        None => true,
        Some(i) => match t.kind(i) {
            INTEGER_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | BOOLEAN_CONSTANT | NULL => true,
            REFERENCE_EXPRESSION => sem.reference(i).is_some_and(|s| s.kind() == ktrs_semantic::SymbolKind::Property && s.info().modifiers.is_const),
            _ => false,
        },
    }
}

/// `checkMembers`: whether to report.
fn check_members(t: &SyntaxTree, sem: Semantic<'_>, class: NodeId, members: &[NodeId]) -> bool {
    let (abstract_members, concrete_members): (Vec<NodeId>, Vec<NodeId>) =
        members.iter().partition(|m| t.is_abstract(**m) || (t.is_open(**m) && has_const_or_no_backing_field(t, sem, **m)));
    if abstract_members.is_empty() && !has_inherited_member(t, sem, class, true) {
        return false;
    }
    if abstract_members.iter().any(|m| t.is_internal(*m) || t.is_protected(*m)) || has_constructor_parameter(t, class) || contains_internal_class(t, class) {
        return false;
    }
    concrete_members.is_empty() && !has_inherited_member(t, sem, class, false)
}

/// The 1.x config of `style:UnnecessaryAbstractClass` (`excludeAnnotatedClasses`, deprecated in
/// 1.23 and removed in 2.0: `.` literal, `*` any).
pub(super) struct Detekt1 {
    pub(super) exclude_annotated_classes: Vec<regex::Regex>,
}

impl Detekt1 {
    pub(super) fn of(config: &Config) -> Option<Detekt1> {
        crate::detekt1::emulates_1x(config).then(|| Detekt1 {
            exclude_annotated_classes: config
                .str_list_or("excludeAnnotatedClasses", &[])
                .iter()
                .map(|g| regex::Regex::new(&g.replace('.', "\\.").replace('*', ".*")).expect("an escaped glob is a valid regex"))
                .collect(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Detekt1Verdict {
    NoConcreteMember,
    NoAbstractMember,
}

/// detekt 1.23.8 `UnnecessaryAbstractClass.check()`, which 2.0 split into
/// `AbstractClassCanBeInterface` (`noConcreteMember`) and `AbstractClassCanBeConcreteClass`
/// (`noAbstractMember`): only classes with the `abstract` modifier (not sealed, also local
/// ones), and open members are concrete.
pub(super) fn detekt1_verdict(t: &SyntaxTree, sem: Semantic<'_>, excluder: &AnnotationExcluder<'_>, class: NodeId) -> Option<Detekt1Verdict> {
    t.name_identifier(class)?;
    if excluder.should_exclude(t, Some(sem), class) || t.is_interface(class) || !t.is_abstract(class) {
        return None;
    }
    let members = members(t, class);
    if !members.is_empty() {
        let (abstract_members, concrete_members): (Vec<NodeId>, Vec<NodeId>) = members.iter().partition(|m| t.is_abstract(**m));
        return if abstract_members.is_empty() && !has_inherited_member(t, sem, class, true) {
            Some(Detekt1Verdict::NoAbstractMember)
        } else if abstract_members.iter().any(|m| t.is_internal(*m) || t.is_protected(*m)) || has_constructor_parameter(t, class) {
            None
        } else if concrete_members.is_empty() && !has_inherited_member(t, sem, class, false) {
            Some(Detekt1Verdict::NoConcreteMember)
        } else {
            None
        };
    }
    // `isAnyParentAbstract()`: some supertype is not an interface.
    let any_parent_abstract = || sem.declaration(class).is_some_and(|c| c.supertypes().into_iter().any(|s| !s.is_any() && s.class_symbol().is_some_and(|k| k.kind() != ktrs_semantic::SymbolKind::Interface)));
    if has_inherited_member(t, sem, class, true) && any_parent_abstract() {
        None
    } else if !has_constructor_parameter(t, class) {
        Some(Detekt1Verdict::NoConcreteMember)
    } else {
        Some(Detekt1Verdict::NoAbstractMember)
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/AbstractClassCanBeInterfaceSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_starts!(reports_an_abstract_class_with_no_concrete_member, "", r#"abstract class A {
    abstract val i: Int
    abstract fun f()
    public abstract fun f2()
}"#, [(1, 16)]);
    typed_starts!(case_1, "", r#"abstract class A"#, [(1, 16)]);
    typed_case!(case_2, "", r#"abstract class A()"#, 1);
    typed_case!(case_3, "", r#"abstract class A {}"#, 1);
    typed_case!(case_4, "", r#"abstract class A() {}"#, 1);
    typed_case!(that_inherits_from_an_interface, "", r#"interface A {
    val i: Int
}
abstract class B : A"#, 1);
    typed_case!(that_inherits_from_another_abstract_class, "", r#"abstract class A {
    // Added non-abstract member to ensure this A class does not get reported
    val nonAbstractMember: Int = 2

    abstract val i: Int
}
abstract class B : A()"#, 0);
    typed_case!(does_not_report_abstract_class_that_inherits_from_an_abstract_class_and_an_interface_in_that_order, "", r#"interface I

abstract class A {
    // Added non-abstract member to ensure this A class does not get reported
    val nonAbstractMember: Int = 2

    abstract val i: Int
}
abstract class B: A(), I"#, 0);
    typed_case!(does_not_report_abstract_class_that_inherits_from_an_interface_and_an_abstract_class_in_that_order, "", r#"interface I

abstract class A {
    // Added non-abstract member to ensure this A class does not get reported
    val nonAbstractMember: Int = 2

    abstract val i: Int
}
abstract class B: I, A()"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_concrete_members_derived_from_a_base_class, "", r#"abstract class A {
    abstract fun f()
    val i: Int = 0
}

abstract class B : A() {
    abstract fun g()
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_internal_abstract_member, "", r#"abstract class A {
    internal abstract fun f()
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_protected_abstract_member, "", r#"abstract class A {
    protected abstract fun f()
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_containing_an_internal_nested_class, "", r#"abstract class A {
    abstract val x: Int
    internal class InternalImpl {
        val data: Int = 42
    }
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_extending_a_class, "", r#"abstract class A : Throwable()"#, 0);
    typed_case!(does_report_an_abstract_class_extending_an_interface, "", r#"abstract class A : Comparable<Int>"#, 1);
    typed_case!(does_not_report_an_abstract_class_extending_a_class_only_containing_abstract_member, "", r#"abstract class A : Throwable() {
    abstract val i: Int
    abstract fun f()
    public abstract fun f2()
}"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_abstract_class, "", r#"abstract class A {
    val i: Int = 0
    fun f() {}
}"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_nested_abstract_class_inside_a_concrete_class, "", r#"class Outer {
    abstract class Inner {
        fun f() {}
    }
}"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_nested_abstract_class_inside_an_interface, "", r#"interface Inner {
    abstract class A {
        fun f() {}
    }
}"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_an_abstract_class_with_just_a_constructor, "", r#"abstract class A(val i: Int)"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_an_abstract_class_with_a_body_and_a_constructor, "", r#"abstract class A(val i: Int) {}"#, 0);
    typed_case!(does_not_report_no_abstract_members_in_an_abstract_class_with_just_a_constructor_parameter, "", r#"abstract class A(i: Int)"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_non_const_open_val_property, "", r#"fun computeSomething(): Int = 456 * 789

abstract class A {
    open val x: Int = computeSomething()
}"#, 0);
    typed_case!(reports_an_abstract_class_with_only_an_open_literal_const_property, "", r#"abstract class A {
    open val x: Int = 404
}"#, 1);
    typed_case!(reports_an_abstract_class_with_only_an_open_val_property_using_a_getter, "", r#"fun computeSomething(): Int = 456 * 789

abstract class A {
    open val x: Int get() = computeSomething()
}"#, 1);
    typed_case!(does_not_report_an_abstract_class_with_no_abstract_member_derived_from_a_class_with_abstract_members, "", r#"abstract class Base {
    abstract val i: Int
    abstract fun f()
    fun f1() {}
}

abstract class Sub : Base() {
    override val i: Int
        get() = 1

    override fun f() {}

    fun g() {}
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_members_and_an_abstract_class_derived_from_it, "", r#"abstract class A {
    abstract val i: Int
    fun f() {}
}

abstract class B : A() {
    fun g() {}
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_constructor_and_an_abstract_class_derived_from_it, "", r#"abstract class A(val i: Int) {
    abstract fun f()
}

abstract class B : A(0) {
    fun g() {}
}"#, 0);
    typed_case!(does_not_report_an_abstract_class_with_a_function_derived_from_an_interface, "", r#"abstract class A : Interface {
    fun g() {}
}

interface Interface {
    fun f()
}"#, 0);
    typed_case!(does_not_report_abstract_classes_with_properties_in_the_primary_constructor, "", r#"interface I {
    fun test(): Int
}
abstract class Test(val x: Int) : I"#, 0);
    typed_case!(does_not_report_a_sealed_class_that_would_otherwise_be_reported, "ignoreSealedClasses: true", r#"sealed class Result {
    data class Success(val data: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 0);
    typed_case!(does_not_report_a_sealed_class_with_only_abstract_members, "ignoreSealedClasses: true", r#"sealed class Result {
    abstract val value: Int
    abstract fun f()
}"#, 0);
    typed_case!(still_reports_a_plain_abstract_class, "ignoreSealedClasses: true", r#"abstract class A {
    abstract val i: Int
    abstract fun f()
}"#, 1);
    typed_case!(defaults_to_false_so_sealed_classes_are_reported, "", r#"sealed class Result {
    data class Success(val data: Int) : Result()
}"#, 1);
    typed_case!(report_a_sealed_class_with_no_abstract_members, "", r#"sealed class Result {
    data class Success(val data: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 1);
    typed_case!(don_t_report_a_sealed_class_with_constructor_params, "", r#"sealed class Result(val value: Int) {
    data class Success(val data: Int) : Result(123)
    data class Failure(val reason: String) : Result(456)
}"#, 0);
    typed_case!(report_a_sealed_class_with_only_abstract_methods, "", r#"sealed class Result {
    abstract fun x()
    data class Success(val data: Int) : Result() {
        override fun x() = println("success!")
    }
    data class Failure(val reason: String) : Result() {
        override fun x() = println("failure...")
    }
}"#, 1);
    typed_case!(report_a_sealed_class_with_open_methods, "", r#"sealed class Result {
    open fun x() = println("default")
    data class Success(val data: Int) : Result() {
        override fun x() = println("success!")
    }
    data class Failure(val reason: String) : Result()
}"#, 1);
    typed_case!(don_t_report_a_sealed_class_with_final_methods, "", r#"sealed class Result {
    fun x() = println("final!") 
    data class Success(val data: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 0);
    typed_case!(report_a_sealed_class_with_only_abstract_properties, "", r#"sealed class Result {
    abstract val x: Int
    data class Success(val data: Int, override val x: Int) : Result()
    data class Failure(val reason: String) : Result() {
        override val x = 789
    }
}"#, 1);
    typed_case!(don_t_report_a_sealed_class_with_non_const_open_val_properties, "", r#"fun computeSomething(): Int = 456 * 789

sealed class Result {
    open val x: Int = computeSomething()
    data class Success(val data: Int, override val x: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 0);
    typed_case!(report_a_sealed_class_with_open_val_property_using_a_getter, "", r#"fun computeSomething(): Int = 456 * 789

sealed class Result {
    open val x: Int get() = computeSomething()
    data class Success(val data: Int, override val x: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 1);
    typed_case!(report_a_sealed_class_with_open_literal_const_properties, "", r#"sealed class Result {
    open val code: Int = 404
    data class Success(val data: Int, override val code: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 1);
    typed_case!(report_a_sealed_class_with_open_const_val_properties, "", r#"const val DEFAULT_CODE = 404

sealed class Result {
    open val code: Int = DEFAULT_CODE
    data class Success(val data: Int, override val code: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 1);
    typed_case!(does_not_report_local_abstract_class_9073, "", r#"class DependencyCollector

inline fun <reified T> newInstance(): T = T::class.java.newInstance()

private fun dependencyCollector(): DependencyCollector {
    abstract class DependencyCollectorCreator {
        abstract val dependencyCollector: DependencyCollector
    }
    return newInstance<DependencyCollectorCreator>().dependencyCollector
}"#, 0);
    typed_case!(don_t_report_a_sealed_class_with_mixed_property_types, "", r#"const val CONST_VALUE = 123
fun computeSomething(): Int = 456 * 789

sealed class Result {
    abstract val abstractVal: Int
    open val openConstVal: Int = CONST_VALUE
    open val openNonConstVal: Int = computeSomething()
    val finalVal: Int = 789

    data class Success(val data: Int, override val abstractVal: Int) : Result()

    data class Failure(val reason: String) : Result() {
        override val abstractVal: Int = 1234
        override var openConstVal: Int = 56789
            set(value) {
                field = value
                computeSomething()
            }
    }
}"#, 0);
    typed_case!(don_t_report_a_sealed_class_with_only_final_properties, "", r#"sealed class Result {
    val x: Int = 123
    data class Success(val data: Int) : Result()
    data class Failure(val reason: String) : Result()
}"#, 0);
    typed_case!(don_t_report_a_sealed_interface, "", r#"sealed interface Result {
    val x: Int
    data class Success(val data: Int, override val x: Int) : Result
    data class Failure(val reason: String) : Result {
        override val x = 789
    }
}"#, 0);
    typed_case!(don_t_report_a_sealed_class_containing_an_internal_implementation_class, "", r#"sealed class Result {
    internal data class Success(val data: Int) : Result()
}"#, 0);
    typed_case!(don_t_report_a_sealed_class_with_abstract_properties_and_an_internal_nested_class, "", r#"sealed class Result {
    abstract val x: Int
    internal data class Success(val data: Int, override val x: Int) : Result()
}"#, 0);
    typed_case!(don_t_report_a_sealed_class_with_multiple_nested_classes_including_an_internal_one, "", r#"sealed class Result {
    abstract val x: Int
    data class Success(val data: Int, override val x: Int) : Result()
    internal data class Loading(override val x: Int) : Result()
    data class Failure(val reason: String, override val x: Int) : Result()
}"#, 0);
    typed_case!(report_a_sealed_class_with_only_public_nested_classes, "", r#"sealed class Result {
    abstract val x: Int
    data class Success(val data: Int, override val x: Int) : Result()
    data class Failure(val reason: String, override val x: Int) : Result()
}"#, 1);
    typed_case!(don_t_report_a_sealed_class_extending_another_class_9182, "", r#"sealed class MyError : Throwable() {
    data class FirstType(val first: String) : MyError()
    data class SecondType(val second: Int) : MyError()
}"#, 0);
    typed_case!(report_a_sealed_class_extending_an_interface, "", r#"sealed class MySerializable : java.io.Serializable {
    data class FirstType(val first: String) : MySerializable()
    data class SecondType(val second: Int) : MySerializable()
}"#, 1);

    /// detekt-cli 1.23.8 (Kotlin 2.0.21 stdlib) reports `V`, `Q` and `R` of this file as
    /// `UnnecessaryAbstractClass`: not the sealed class, and `P` has the concrete (open) `a`.
    #[test]
    fn detekt1_unnecessary_abstract_class() {
        let code = r#"interface D {
    val name: String
    val x: Boolean get() = true
    fun f(): String
}

abstract class V(override val name: String) : D {
    override fun f() = ""
    fun g() = 1
}

abstract class P {
    open fun a(): String = "x"
    abstract fun b(): String
}

sealed class S {
    data class A(val a: Int) : S()
}

abstract class Q {
    abstract fun b(): String
}

abstract class R {
    fun c() = 1
}

@Deprecated("x")
abstract class Excluded {
    abstract fun b(): String
}
"#;
        let lint = |p: crate::rule::RuleProvider, cfg: &str| crate::rules::detekt::test_util::lint_typed_1x(p, cfg, code).map(|i| crate::rules::detekt::test_util::starts(&i));
        let Some(interface) = lint(super::provider(), "") else { return };
        assert_eq!(interface, [(21, 16), (30, 16)]);
        assert_eq!(lint(super::provider(), "excludeAnnotatedClasses: ['Deprecated']").unwrap(), [(21, 16)]);
        assert_eq!(lint(crate::rules::detekt::style::abstract_class_can_be_concrete_class::provider(), "").unwrap(), [(7, 16), (25, 16)]);
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", code).unwrap();
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(12, 16), (17, 14), (21, 16), (30, 16)]);
    }
}

