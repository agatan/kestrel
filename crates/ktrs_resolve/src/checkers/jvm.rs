//! `JvmDeclarationCheckers`, `JvmExpressionCheckers`, `JvmTypeCheckers`.
//!
//! Port of the checker sets of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/
//! analysis/jvm/checkers/{JvmDeclarationCheckers,JvmExpressionCheckers,JvmTypeCheckers}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; only ported checkers are
//! listed.

use super::declaration::{jvm_annotations, jvm_declarations, jvm_names};
use super::expression::java_nullability as jn;
use super::registry::{Checkers, DeclarationCheckers, ExpressionCheckers, TypeCheckers};

pub fn jvm_checkers() -> Checkers {
    Checkers {
        declarations: DeclarationCheckers {
            basic: vec![
                jvm_names::declaration_checker,
                jvm_annotations::jvm_static_checker,
                jvm_declarations::jvm_external_declaration_checker,
                jvm_declarations::jvm_name_checker,
                super::declaration::repeatable_annotations::repeatable_annotation_checker,
                jvm_declarations::jvm_default_checker,
                super::declaration::jvm_expose_boxed::jvm_expose_boxed_checker,
            ],
            function: vec![
                jvm_declarations::synchronized_annotation_checker,
                jvm_declarations::overloads_checker,
                super::declaration::accidental_override_clash::accidental_override_clash_checker,
            ],
            type_parameter: vec![jvm_declarations::upper_bounds_checker],
            file: vec![
                jvm_names::file_checker,
                jvm_declarations::jvm_name_file_checker,
            ],
            callable: vec![jvm_declarations::function_delegate_member_name_clash_checker],
            property: vec![
                jn::property_java_nullability_warning_checker,
                jvm_annotations::jvm_field_applicability_checker,
                jvm_declarations::synchronized_annotation_checker,
                jvm_declarations::overloads_checker,
                jvm_declarations::jvm_synthetic_applicability_checker,
            ],
            regular_class: vec![super::declaration::value_class::jvm_inline_applicability_checker],
            class_like: vec![super::declaration::conflicts::jvm_conflicts_checker],
            class: vec![
                super::declaration::property_hides_java_field::property_hides_java_field_checker,
                jvm_declarations::implementation_by_delegation_with_different_generic_signature_checker,
                jvm_declarations::strictfp_applicability_checker,
            ],
            ..Default::default()
        },
        types: TypeCheckers { type_ref: vec![
            jvm_names::functional_type_parameter_checker,
            super::expression::jvm_module_accessibility::jvm_module_accessibility_type_checker,
        ] },
        expressions: ExpressionCheckers {
            basic: vec![
                super::expression::java_inherits_kt_private_class::java_class_inherits_kt_private_class_checker,
                super::expression::jvm_serializable_lambda::jvm_serializable_lambda_checker,
                jvm_declarations::strictfp_object_literal_checker,
                super::expression::reflection_api::reflection_api_call_checker,
                super::expression::protected_companion::protected_in_super_class_companion_call_checker,
            ],
            qualified_access_expression: vec![super::expression::jvm_module_accessibility::jvm_module_accessibility_qualified_access_checker],
            resolved_qualifier: vec![super::expression::jvm_module_accessibility::jvm_module_accessibility_resolved_qualifier_checker],
            annotation_call: vec![super::expression::java_annotations::java_annotations_checker],
            property_access_expression: vec![super::expression::java_field_shadowed::field_access_shadowed_by_invisible_kotlin_property_checker],
            callable_reference_access: vec![
                jvm_declarations::java_sam_interface_constructor_reference_checker,
                jvm_declarations::unsupported_synthetic_callable_reference_checker,
                super::expression::java_field_shadowed::field_access_shadowed_by_invisible_kotlin_property_checker,
            ],
            equality_operator_call: vec![super::expression::value_based_identity::identity_equals_on_java_value_based_class_checker],
            function_call: vec![
                jn::qualified_access_java_nullability_warning_checker,
                super::expression::java_generic_variance::java_generic_variance_violation_type_checker,
                super::expression::polymorphic_signature::polymorphic_signature_call_checker,
                super::expression::critical_section::suspension_point_inside_mutex_lock_checker,
                super::expression::jvm_operators::inconsistent_operator_from_java_call_checker,
                super::expression::value_based_identity::identity_sensitive_call_with_value_type_object_checker,
            ],
            throw_expression: vec![jn::throw_java_nullability_warning_checker],
            variable_assignment: vec![jn::assignment_java_nullability_warning_checker],
            boolean_operator_expression: vec![jn::condition_java_nullability_warning_checker],
            loop_expression: vec![jn::condition_java_nullability_warning_checker],
            when_expression: vec![jn::condition_java_nullability_warning_checker],
            return_expression: vec![jn::return_java_nullability_warning_checker],
            ..Default::default()
        },
    }
}
