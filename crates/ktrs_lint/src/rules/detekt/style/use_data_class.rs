//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UseDataClass.kt from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use ktrs_syntax::kind::SyntaxKind::*;
pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UseDataClass",
            rule_set: "style",
            description: "Classes that do nothing but hold data should be replaced with a data class.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |m, c| {
            Box::new(UseDataClass {
                meta: m.clone(),
                allow_vars: c.bool_or("allowVars", false),
            })
        },
    }
}
struct UseDataClass {
    meta: RuleMeta,
    allow_vars: bool,
}
impl Rule for UseDataClass {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }
    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &n in ctx.nodes(CLASS) {
            if t.is_interface(n)
                || [
                    DATA_KEYWORD,
                    ENUM_KEYWORD,
                    ANNOTATION_KEYWORD,
                    SEALED_KEYWORD,
                    INLINE_KEYWORD,
                    VALUE_KEYWORD,
                    INNER_KEYWORD,
                    EXPECT_KEYWORD,
                    ABSTRACT_KEYWORD,
                    OPEN_KEYWORD,
                ]
                .iter()
                .any(|k| t.has_modifier(n, *k))
            {
                continue;
            }
            let primary = t.primary_constructor(n);
            let declarations = t.body_declarations(n);
            if primary.is_none_or(|p| t.is_private(p))
                && declarations
                    .iter()
                    .filter(|d| t.kind(**d) == SECONDARY_CONSTRUCTOR)
                    .all(|c| t.is_private(*c))
            {
                continue;
            }
            if !t.super_type_list_entries(n).iter().all(|e| {
                if t.node_text(*e).contains(" by ") {
                    return false;
                }
                let Some(r) = t.super_type_entry_type_reference(*e) else {
                    return false;
                };
                let name = t
                    .descendants(r)
                    .find(|c| t.kind(*c) == USER_TYPE)
                    .and_then(|u| t.user_type_referenced_name(u));
                ctx.nodes(CLASS).iter().any(|c| {
                    t.parent(*c).is_some_and(|p| t.kind(p) == KT_FILE)
                        && t.is_interface(*c)
                        && t.name(*c) == name
                })
            }) {
                continue;
            }
            let parameters = primary.map(|p| t.value_parameters(p)).unwrap_or_default();
            let properties: Vec<_> = declarations
                .iter()
                .copied()
                .filter(|d| t.kind(*d) == PROPERTY)
                .collect();
            if parameters.iter().any(|p| !t.has_val_or_var(*p))
                || (properties.is_empty() && parameters.is_empty())
            {
                continue;
            }
            if properties.iter().any(|p| {
                t.property_delegate(*p).is_some()
                    || t.property_accessor(*p, true).is_some()
                    || t.property_accessor(*p, false)
                        .is_some_and(|s| t.body_expression(s).is_some())
            }) {
                continue;
            }
            if self.allow_vars && properties.iter().chain(&parameters).any(|p| t.is_var(*p)) {
                continue;
            }
            let class_type = sem.declaration(n).and_then(|s| s.return_type());
            if !declarations
                .iter()
                .filter(|d| t.kind(**d) == FUN)
                .all(|f| match t.name(*f) {
                    Some("hashCode" | "equals" | "toString") => true,
                    Some("copy") => class_type.is_none_or(|ty| {
                        sem.declaration(*f).is_some_and(|s| {
                            s.return_type().is_some_and(|r| r == ty)
                                && s.value_parameters().len() == parameters.len()
                                && s.value_parameters().iter().zip(&parameters).all(|(a, b)| {
                                    t.type_reference(*b)
                                        .and_then(|r| sem.type_reference(r))
                                        .is_some_and(|ty| sem.ty(a.ty) == ty)
                                })
                        })
                    }),
                    _ => false,
                })
            {
                continue;
            }
            if let Some(name) = t.name_identifier(n) {
                let name_node = t.node(name);
                ctx.report_range(n,name_node.start,name_node.end,format!("The class {} defines no functionality and only holds data. Consider converting it to a data class.",t.name(n).unwrap_or("<no name provided>")));
            }
        }
    }
}

// Port of UseDataClassSpec.kt (detekt v2.0.0-alpha.6).
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_typed, starts, trim_indent};
    use crate::typed_case;
    typed_case!(
        does_not_report_a_valid_class,
        "",
        r###"
                class NoDataClassCandidate(val i: Int) {
                    val i2: Int = 0
                    fun f() {
                        println()
                    }
                    object Obj
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_class_with_non_property_parameters,
        "",
        r###"
                class NoDataClassCandidate(val a: Int, b: Int) {
                    val c = 2 * b
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_class_with_additional_method,
        "",
        r###"
                class NoDataClassCandidateWithAdditionalMethod(val i: Int) {
                    fun f1() {
                        println()
                    }
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_class_with_a_private_constructor,
        "",
        r###"
                class NoDataClassCandidateWithOnlyPrivateCtor1 private constructor(val i: Int)
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_class_with_a_private_explicit_constructor,
        "",
        r###"
                class NoDataClassCandidateWithOnlyPrivateCtor2 {
                    private constructor(i: Int)
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_sealed_class,
        "",
        r###"
                sealed class NoDataClassBecauseItsSealed {
                    data class Success(val any: Any) : NoDataClassBecauseItsSealed()
                    data class Error(val error: Throwable) : NoDataClassBecauseItsSealed()
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_enum_class,
        "",
        r###"
                enum class EnumNoDataClass(val i: Int) {
                    FIRST(1), SECOND(2);
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_annotation_class,
        "",
        r###"
                annotation class AnnotationNoDataClass(val i: Int)
            "###,
        0
    );
    typed_case!(
        does_not_report_a_candidate_with_an_interface_that_has_methods,
        "",
        r###"
                interface SomeInterface {
                    fun foo(): Int
                }
                
                class NotDataClassBecauseItsImplementingInterfaceWithMethods(val i : Int): SomeInterface {
                    override fun foo() = i
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_an_existing_data_class_candidate_with_an_interface,
        "",
        r###"
                interface SimpleInterface {
                    val i: Int
                }
                
                data class DataClass(override val i: Int): SimpleInterface
            "###,
        0
    );
    typed_case!(
        does_not_report_a_class_extending_a_class_and_implementing_an_interface,
        "",
        r###"
                interface SimpleInterface {
                    val i: Int
                }
                
                open class BaseClass(open val j: Int)
                
                class DataClass(override val i: Int, override val j: Int): SimpleInterface, BaseClass(j)
            "###,
        0
    );
    typed_case!(
        does_not_report_a_class_with_delegating_interface,
        "",
        r###"
                interface I
                class B() : I
                class A(val b: B) : I by b
            "###,
        0
    );
    typed_case!(
        does_not_report_a_class_with_a_computed_property_that_has_a_custom_getter_5339,
        "",
        r###"
                class NoDataClassCandidateWithComputedProperty(private val root: String) {
                    val startTime: Int
                        get() = root.length
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_a_class_with_a_property_that_has_a_custom_setter_with_a_body_5339,
        "",
        r###"
                class NoDataClassCandidateWithCustomSetter(private val sink: StringBuilder) {
                    var lastMessage: String = ""
                        set(value) {
                            field = value
                            sink.append(value)
                        }
                }
            "###,
        0
    );
    #[test]
    fn does_report_a_data_class_candidate_on_the_class_name() {
        let code = trim_indent(
            r###"
                class DataClassCandidate1(val i: Int)
            "###,
        );
        let issues = lint_typed(super::provider(), "", &code).expect("Kotlin stdlib required");
        assert_eq!(issues.len(), 1, "{issues:#?}");
        assert_eq!(starts(&issues), vec![(1, 7)]);
    }
    typed_case!(
        does_report_a_candidate_class_with_extra_property,
        "",
        r###"
                class DataClassCandidateWithProperties(val i: Int) {
                    val i2: Int = 0
                }
            "###,
        1
    );
    typed_case!(
        does_report_a_candidate_class_with_extra_public_constructor,
        "",
        r###"
                class DataClassCandidate2(val s: String) {
                    private constructor(i: Int) : this(i.toString())
                }
            "###,
        1
    );
    typed_case!(
        does_report_a_candidate_class_with_both_a_private_and_public_constructor,
        "",
        r###"
                class DataClassCandidate3 private constructor(val s: String) {
                    constructor(i: Int) : this(i.toString())
                }
            "###,
        1
    );
    typed_case!(
        does_report_a_candidate_class_with_overridden_data_class_methods,
        "",
        r###"
                class DataClassCandidateWithOverriddenMethods(val i: Int) {
                    override fun equals(other: Any?): Boolean {
                        return super.equals(other)
                    }
                    override fun hashCode(): Int {
                        return super.hashCode()
                    }
                    override fun toString(): String {
                        return super.toString()
                    }
                }
            "###,
        1
    );
    typed_case!(
        does_report_a_candidate_class_with_a_simple_interface_extension,
        "",
        r###"
                interface SimpleInterface
                class DataClass(val i: Int): SimpleInterface
            "###,
        1
    );
    typed_case!(
        does_report_a_candidate_class_with_an_interface_extension_that_overrides_vals,
        "",
        r###"
                interface SimpleInterface {
                    val i: Int
                }
                
                class DataClass(override val i: Int): SimpleInterface
            "###,
        1
    );
    typed_case!(
        does_report_a_class_whose_only_property_has_a_visibility_only_setter_5339,
        "",
        r###"
                class DataClassCandidateWithPrivateSetter(val i: Int) {
                    var mutable: Int = 0
                        private set
                }
            "###,
        1
    );
    typed_case!(
        does_report_with_copy_method,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(a: Int, b: String): D = D(a, b)
                }
            "###,
        1
    );
    typed_case!(
        does_report_with_copy_method_which_has_an_implicit_return_type,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(a: Int, b: String) = D(a, b)
                }
            "###,
        1
    );
    typed_case!(
        does_not_report_with_copy_method_which_has_no_parameters,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(): D = D(0, "")
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_with_copy_method_which_has_more_parameters_than_the_primary_constructor,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(a: Int, b: String, c: String): D = D(a, b + c)
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_with_copy_method_which_has_different_parameter_types,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(a: Int, b: Int): D = D(a, b.toString())
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_with_copy_method_which_has_different_parameter_types_2,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(a: Int, b: String?): D = D(a, b.toString())
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_with_copy_method_which_has_a_different_return_type,
        "",
        r###"
                class D(val a: Int, val b: String) {
                    fun copy(a: Int, b: String) {
                    }
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_class_with_mutable_constructor_parameter,
        "allowVars: true",
        r###"class DataClassCandidateWithVar(var i: Int)"###,
        0
    );
    typed_case!(
        does_not_report_class_with_mutable_properties,
        "allowVars: true",
        r###"
                class DataClassCandidateWithProperties(var i: Int) {
                    var i2: Int = 0
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_class_with_both_mutable_property_and_immutable_parameters,
        "allowVars: true",
        r###"
                class DataClassCandidateWithMixedProperties(val i: Int) {
                    var i2: Int = 0
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_class_with_both_mutable_parameter_and_immutable_property,
        "allowVars: true",
        r###"
                class DataClassCandidateWithMixedProperties(var i: Int) {
                    val i2: Int = 0
                }
            "###,
        0
    );
    typed_case!(
        does_not_report_inline_classes,
        "",
        r###"inline class A(val x: Int)"###,
        0
    );
    typed_case!(
        does_not_report_value_classes,
        "",
        r###"
            @JvmInline
            value class A(val x: Int)
        "###,
        0
    );
    typed_case!(
        does_not_report_a_class_with_a_delegated_property,
        "",
        r###"
            import kotlin.properties.Delegates
            class C(val i: Int) {
                var prop: String by Delegates.observable("") {
                        prop, old, new -> println("")
                }
            }
        "###,
        0
    );
    typed_case!(
        reports_class_with_nested_delegation,
        "",
        r###"
            import kotlin.properties.Delegates
            class C(val i: Int) {
                var prop: C = C(1).apply {
                    var str: String by Delegates.observable("") {
                            prop, old, new -> println("")
                    }
                }
            }
        "###,
        1
    );
    typed_case!(
        does_not_report_inner_classes,
        "",
        r###"
            class Outer {
                inner class Inner(val x: Int)
            }
        "###,
        0
    );
    typed_case!(
        does_not_report_expected_classes,
        "",
        r###"
            expect class Foo() {
                val bar: String
            }
        "###,
        0
    );
}
