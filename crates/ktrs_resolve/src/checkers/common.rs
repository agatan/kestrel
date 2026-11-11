//! `CommonDeclarationCheckers`, `CommonExpressionCheckers`, `CommonTypeCheckers`.
//!
//! Port of the checker sets of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/{CommonDeclarationCheckers,CommonExpressionCheckers,CommonTypeCheckers}.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; only ported checkers are
//! listed, in upstream order.

use super::declaration::{annotation_class, annotation_target, anonymous_function_type_parameters, class_variance, conflicts, const_property, delegated_property, exposed_visibility, lateinit, modifier, not_implemented, operator_modifier, overrides, type_parameter_bounds};
use super::expression::{annotation_arguments, cast_operators, conversion, data_class_copy, deprecation, opt_in, equality, exhaustive_when, nullability, type_mismatch};
use super::registry::{Checkers, DeclarationCheckers, ExpressionCheckers, TypeCheckers};
use super::types::{platform_class_mapped, projection_relation, redundant_nullable, upper_bound};

pub fn common_checkers() -> Checkers {
    Checkers { declarations: declaration_checkers(), expressions: expression_checkers(), types: type_checkers() }
}

fn declaration_checkers() -> DeclarationCheckers {
    DeclarationCheckers {
        basic: vec![super::declaration::repeated_annotations::declaration_checker, super::declaration::unused_expression::unused_expression_checker, modifier::modifier_checker, conflicts::local_redeclarations_checker, exposed_visibility::exposed_visibility_checker, annotation_target::annotation_target_checker],
        file: vec![conflicts::conflicts_file_checker, deprecation::deprecated_import_checker],
        class: vec![super::declaration::annotation_declarations::annotation_class_declaration_checker, super::declaration::class_kinds::class_kind_checker, super::declaration::constructor_delegation::constructor_delegation_checker,super::declaration::supertypes::supertypes_checker, super::declaration::supertypes::primary_constructor_supertype_checker,class_variance::class_variance_checker, conflicts::conflicts_class_checker, overrides::override_checker, not_implemented::not_implemented_override_checker, data_class_copy::data_class_non_public_constructor_checker],
        type_parameter: vec![type_parameter_bounds::type_parameter_bounds_checker],
        property: vec![super::declaration::property_accessors::property_accessors_checker, super::expression::jumps::implicit_nothing_checker, type_mismatch::initializer_type_mismatch_checker, const_property::const_property_checker, delegated_property::delegated_property_checker, lateinit::inapplicable_lateinit_checker],
        function: vec![super::declaration::parameters::function_parameter_checker,operator_modifier::operator_modifier_checker],
        simple_function: vec![super::declaration::functions::function_declaration_checker,super::expression::jumps::implicit_nothing_checker, overrides::parameter_name_changed_on_override_checker],
        anonymous_function: vec![anonymous_function_type_parameters::anonymous_function_type_parameters_checker],
        constructor: vec![super::declaration::class_kinds::constructor_allowed_checker],
        value_parameter: vec![annotation_class::annotation_parameter_default_value_checker],
        ..Default::default()
    }
}

fn expression_checkers() -> ExpressionCheckers {
    ExpressionCheckers {
        basic: vec![super::declaration::repeated_annotations::expression_checker, deprecation::deprecation_checker, opt_in::opt_in_usage_access_checker, annotation_target::expression_annotation_checker],
        resolved_qualifier: vec![deprecation::deprecated_qualifier_checker],
        type_operator_call: vec![cast_operators::cast_operators_checker],
        qualified_access_expression: vec![super::expression::suspend_call::suspend_call_checker, data_class_copy::data_class_copy_usage_checker, upper_bound::upper_bound_violated_qualified_access_checker],
        property_access_expression: vec![super::declaration::parameters::uninitialized_parameter_checker],
        function_call: vec![conversion::redundant_call_of_conversion_method_checker],
        equality_operator_call: vec![equality::equality_compatibility_checker],
        safe_call_expression: vec![nullability::unnecessary_safe_call_checker],
        check_not_null_call: vec![nullability::not_null_assertion_checker],
        elvis_expression: vec![nullability::useless_elvis_checker],
        when_expression: vec![exhaustive_when::exhaustive_when_checker],
        loop_jump: vec![super::expression::jumps::loop_jump_checker],
        return_expression: vec![super::expression::jumps::return_syntax_checker, type_mismatch::function_return_type_mismatch_checker],
        variable_assignment: vec![super::expression::reassignment::reassignment_and_invisible_setter_checker, type_mismatch::assignment_type_mismatch_checker],
        block: vec![conflicts::conflicts_block_checker],
        annotation_call: vec![annotation_arguments::annotation_expression_checker],
        ..Default::default()
    }
}

fn type_checkers() -> TypeCheckers {
    TypeCheckers {
        type_ref: vec![super::declaration::repeated_annotations::type_checker, deprecation::deprecated_type_checker, opt_in::opt_in_usage_type_ref_checker, upper_bound::upper_bound_violated_type_checker, redundant_nullable::redundant_nullable_checker, platform_class_mapped::platform_class_mapped_to_kotlin_type_ref_checker, annotation_target::type_annotation_checker, projection_relation::projection_relation_checker],
    }
}
