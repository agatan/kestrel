//! `CommonDeclarationCheckers`, `CommonExpressionCheckers`, `CommonTypeCheckers`.
//!
//! Port of the checker sets of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/{CommonDeclarationCheckers,CommonExpressionCheckers,CommonTypeCheckers}.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; only ported checkers are
//! listed, in upstream order.

use super::declaration::{constructor_delegation, supertypes};
use super::declaration::{class_kinds, value_class};
use super::declaration::functions;
use super::declaration::{annotation_class, annotation_target, anonymous_function_type_parameters, class_variance, conflicts, const_property, delegated_property, exposed_visibility, lateinit, modifier, not_implemented, operator_modifier, overrides, property_initialization, type_parameter_bounds};
use super::expression::{annotation_arguments, cast_operators, conversion, data_class_copy, deprecation, opt_in, equality, exhaustive_when, nullability, type_mismatch};
use super::registry::{Checkers, DeclarationCheckers, ExpressionCheckers, TypeCheckers};
use super::types::{platform_class_mapped, projection_relation, redundant_nullable, upper_bound};

pub fn common_checkers() -> Checkers {
    Checkers { declarations: declaration_checkers(), expressions: expression_checkers(), types: type_checkers() }
}

fn declaration_checkers() -> DeclarationCheckers {
    DeclarationCheckers {
        basic: vec![
            super::declaration::unused_expression::unused_expression_checker,
            super::expression::missing_dependency_supertype::missing_dependency_supertype_in_declarations_checker,
            super::declaration::ambiguous_anonymous_type::ambiguous_anonymous_type_checker,
            modifier::modifier_checker,
            super::declaration::small_checkers::return_value_annotations_checker,
            super::declaration::context_parameters::context_parameters_declaration_checker,
            super::declaration::type_constraints::type_constraints_checker,
            conflicts::local_redeclarations_checker,
            exposed_visibility::exposed_visibility_checker,
            annotation_target::annotation_target_checker,
            super::declaration::published_api::published_api_checker,
            super::declaration::explicit_api::explicit_api_declaration_checker,
            super::declaration::cyclic_type_bounds::cyclic_type_bounds_checker,
            opt_in::opt_in_marked_declaration_checker,
            super::expression::underscore::reserved_underscore_declaration_checker,
        ],
        file: vec![
            annotation_target::file_annotation_checker,
            super::declaration::modifier::package_modifier_checker,
            super::declaration::small_checkers::return_value_file_annotations_checker,
            super::declaration::context_parameters::context_parameters_package_checker,
            conflicts::conflicts_file_checker,
            conflicts::package_conflicts_with_classifier_checker,
            deprecation::deprecated_import_checker,
            super::expression::large_arity::too_large_function_import_checker,
            property_initialization::top_level_properties_checker,
            super::types::platform_class_mapped::platform_class_mapped_to_kotlin_imports_checker,
        ],
        class: vec![
            data_class_copy::data_class_consistent_copy_annotation_checker,
            super::declaration::small_checkers::bad_inherited_java_signatures_checker,
            super::declaration::annotation_class_inheritance::annotation_class_inheritance_checker,
            supertypes::supertypes_checker,
            supertypes::delegate_field_type_mismatch_checker,
            supertypes::primary_constructor_super_type_checker,
            supertypes::sealed_supertype_checker,
            class_variance::class_variance_checker,
            property_initialization::member_properties_checker,
            conflicts::conflicts_class_checker,
            overrides::override_checker,
            not_implemented::not_implemented_override_checker,
            data_class_copy::data_class_non_public_constructor_checker,
            class_kinds::not_implemented_override_simple_enum_entry_checker,
            class_kinds::throwable_subclass_checker,
            class_kinds::type_parameters_in_object_checker,
            super::declaration::open_member::open_member_checker,
            super::declaration::mixed_functional_types::mixed_functional_types_in_supertypes_checker,
            super::declaration::implementation_mismatch::implementation_mismatch_checker,
            super::declaration::multiple_defaults::multiple_defaults_inherited_from_supertypes_checker,
        ],
        type_alias: vec![super::declaration::type_alias::any_type_alias_checker],
        regular_class: vec![
            super::declaration::outer_class_arguments::outer_class_arguments_required_checker,
            super::declaration::type_parameter_graphs::finite_bound_restriction_checker,
            super::declaration::type_parameter_graphs::non_expansive_inheritance_restriction_checker,
            super::declaration::object_constructor::object_constructor_checker,
            constructor_delegation::constructor_delegation_issues_checker,
            supertypes::delegation_in_interface_checker,
            annotation_class::annotation_class_declaration_checker,
            class_kinds::enum_class_simple_checker,
            class_kinds::local_entity_not_allowed_checker,
            class_kinds::many_companion_objects_checker,
            class_kinds::data_class_primary_constructor_checker,
            class_kinds::nested_class_checker,
            value_class::value_class_declaration_checker,
            class_kinds::inline_class_declaration_checker,
            super::declaration::fun_interface::fun_interface_declaration_checker,
            opt_in::opt_in_annotation_class_checker,
            super::declaration::small_checkers::class_members_checker,
            super::declaration::inline_functions::inline_body_regular_class_checker,
        ],
        constructor: vec![
            class_kinds::constructor_allowed_checker,
            super::declaration::small_checkers::missing_constructor_keyword_checker,
        ],
        enum_entry: vec![
            class_kinds::enum_entries_redeclaration_checker,
            opt_in::opt_in_enum_entry_checker,
        ],
        type_parameter: vec![
            super::declaration::type_constraints::annotation_in_where_clause_checker,
            type_parameter_bounds::type_parameter_bounds_checker,
            super::declaration::inline_functions::reified_type_parameter_checker,
            super::declaration::small_checkers::type_parameter_variance_checker,
        ],
        property: vec![
            super::declaration::context_parameters::coroutine_context_as_context_parameter_declaration_checker,
            super::declaration::context_parameters::contextual_property_with_backing_field_checker,
            super::expression::jumps::implicit_nothing_checker,
            super::declaration::property_from_parameter::property_from_parameter_checker,
            type_mismatch::initializer_type_mismatch_checker,
            const_property::const_property_checker,
            delegated_property::delegated_property_checker,
            lateinit::inapplicable_lateinit_checker,
            super::declaration::property_accessors::property_accessors_types_checker,
            super::declaration::inline_functions::inline_property_checker,
            super::declaration::property_field_type::property_field_type_checker,
            super::declaration::small_checkers::property_type_parameters_checker,
            super::declaration::small_checkers::delegate_uses_extension_property_type_parameter_checker,
        ],
        function: vec![
            super::declaration::context_parameters::coroutine_context_as_context_parameter_declaration_checker,
            functions::function_parameter_checker,
            functions::non_member_functions_checker,
            functions::infix_function_declaration_checker,
            operator_modifier::operator_modifier_checker,
            super::declaration::inline_functions::inline_declaration_checker,
            super::declaration::tailrec::tailrec_function_checker,
            super::declaration::contracts::contract_checker,
        ],
        simple_function: vec![
            functions::member_functions_checker,
            functions::function_name_checker,
            super::expression::jumps::implicit_nothing_checker,
            overrides::parameter_name_changed_on_override_checker,
            super::declaration::small_checkers::data_object_content_checker,
            super::declaration::inline_functions::inline_body_named_function_checker,
            super::declaration::small_checkers::function_type_parameters_syntax_checker,
        ],
        anonymous_function: vec![
            super::expression::missing_dependency::missing_dependency_class_for_lambda_receiver_checker,
            anonymous_function_type_parameters::anonymous_function_type_parameters_checker,
            super::declaration::small_checkers::anonymous_function_checker,
        ],
        value_parameter: vec![
            super::expression::missing_dependency::missing_dependency_class_for_lambda_parameter_checker,
            type_mismatch::value_parameter_default_value_type_mismatch_checker,
            annotation_class::annotation_parameter_default_value_checker,
        ],
        backing_field: vec![super::declaration::small_checkers::explicit_backing_field_forbidden_checker],
        callable: vec![
            super::expression::missing_dependency::implicit_return_type_annotation_missing_dependency_checker,
            super::declaration::extension_shadowed::extension_shadowed_by_member_checker,
            super::declaration::companion_extension::companion_extension_checker,
        ],
        ..Default::default()
    }
}

fn expression_checkers() -> ExpressionCheckers {
    ExpressionCheckers {
        basic: vec![
            super::declaration::inline_functions::inline_exposed_less_visible_receiver_checker,
            deprecation::deprecation_checker,
            super::expression::prefix_and_suffix::prefix_and_suffix_checker,
            opt_in::opt_in_usage_access_checker,
            annotation_target::expression_annotation_checker,
            super::expression::expression_expected::expression_expected_checker,
            super::declaration::inline_functions::inline_body_checker,
            super::expression::recursive_problem::recursive_problem_checker,
            super::expression::underscore::underscore_checker,
        ],
        resolved_qualifier: vec![
            deprecation::deprecated_qualifier_checker,
            opt_in::opt_in_usage_qualifier_checker,
            super::expression::qualifiers::standalone_qualifier_checker,
            super::expression::qualifiers::package_on_lhs_qualifier_checker,
            super::expression::qualifiers::visibility_qualifier_checker,
        ],
        type_operator_call: vec![cast_operators::cast_operators_checker],
        callable_reference_access: vec![
            super::expression::callable_reference::callable_reference_checker,
            super::expression::type_in_lhs_of_callable_reference::type_in_lhs_of_callable_reference_checker,
            super::expression::large_arity::large_arity_function_callable_reference_checker,
        ],
        property_access_expression: vec![super::expression::qualifiers::property_access_type_arguments_checker],
        qualified_access_expression: vec![
            super::expression::missing_dependency_supertype::missing_dependency_supertype_in_qualified_access_checker,
            super::types::array_of_nothing::array_of_nothing_qualified_checker,
            super::declaration::inline_functions::inline_exposed_less_visible_type_qualified_access_checker,
            super::expression::suspend_call::suspend_call_checker,
            super::expression::projections_on_non_class_type_argument::projections_on_non_class_type_argument_checker,
            super::expression::private_to_this::private_to_this_access_checker,
            super::expression::missing_dependency::missing_dependency_class_checker,
            super::expression::lateinit_intrinsic::lateinit_intrinsic_applicability_checker,
            data_class_copy::data_class_copy_usage_checker,
            upper_bound::upper_bound_violated_qualified_access_checker,
            super::expression::instantiation::class_instantiation_checker,
            super::expression::instantiation::abstract_super_call_checker,
            super::expression::reified::reified_checker,
            platform_class_mapped::platform_class_mapped_to_kotlin_implicit_type_argument_checker,
            super::expression::type_parameter_access::type_parameter_in_qualified_access_checker,
        ],
        function_call: vec![
            super::expression::optional_expectation::optional_expectation_expression_checker,
            super::expression::convention_calls::convention_function_call_checker,
            super::expression::spread_of_nullable::spread_of_nullable_checker,
            super::expression::division_by_zero::division_by_zero_checker,
            super::expression::trim_margin::trim_margin_blank_prefix_checker,
            conversion::redundant_call_of_conversion_method_checker,
            super::expression::convention_calls::assignment_operator_call_checker,
            super::expression::instantiation::constructor_call_checker,
            super::expression::instantiation::super_call_with_defaults_checker,
            super::declaration::contracts::contract_not_first_statement_checker,
            super::types::platform_class_mapped::platform_class_mapped_to_kotlin_constructor_call_checker,
        ],
        equality_operator_call: vec![equality::equality_compatibility_checker],
        safe_call_expression: vec![nullability::unnecessary_safe_call_checker],
        check_not_null_call: vec![nullability::not_null_assertion_checker],
        elvis_expression: vec![nullability::useless_elvis_checker],
        try_expression: vec![super::expression::throw_catch::catch_parameter_checker],
        get_class_call: vec![
            super::types::array_of_nothing::array_of_nothing_class_literal_checker,
            super::expression::class_literal::class_literal_checker,
        ],
        throw_expression: vec![super::expression::throw_catch::throw_expression_type_checker],
        when_expression: vec![
            exhaustive_when::exhaustive_when_checker,
            super::expression::conditions::when_condition_checker,
            super::expression::conditions::comma_in_when_condition_checker,
            super::expression::when_subject::when_subject_checker,
            super::expression::confusing_when_branch::confusing_when_branch_checker,
        ],
        loop_expression: vec![
            super::expression::conditions::loop_condition_checker,
            super::expression::expression_expected::for_loop_statement_assignment_checker,
        ],
        boolean_operator_expression: vec![super::expression::conditions::logic_expression_type_checker],
        loop_jump: vec![super::expression::jumps::loop_jump_checker],
        return_expression: vec![
            super::expression::jumps::return_syntax_checker,
            type_mismatch::function_return_type_mismatch_checker,
        ],
        variable_assignment: vec![
            super::expression::reassignment::reassignment_and_invisible_setter_checker,
            super::expression::initialization_before_declaration::initialization_before_declaration_checker,
            type_mismatch::assignment_type_mismatch_checker,
        ],
        block: vec![
            super::declaration::small_checkers::single_named_function_checker,
            super::expression::convention_calls::for_loop_checker,
            conflicts::conflicts_block_checker,
            super::expression::convention_calls::destructuring_declaration_checker,
        ],
        annotation_call: vec![
            annotation_arguments::annotation_expression_checker,
            opt_in::opt_in_annotation_call_checker,
        ],
        call: vec![super::expression::named_vararg::named_vararg_checker],
        inaccessible_receiver: vec![super::expression::receiver_access_before_super_call::receiver_access_before_super_call_checker],
        collection_literal: vec![super::expression::collection_literal::unsupported_collection_literal_checker],
        ..Default::default()
    }
}

fn type_checkers() -> TypeCheckers {
    TypeCheckers {
        type_ref: vec![
            super::expression::optional_expectation::optional_expectation_type_checker,
            super::declaration::context_parameters::coroutine_context_as_context_parameter_type_ref_checker,
            deprecation::deprecated_type_checker,
            super::expression::missing_dependency::missing_dependency_class_in_type_alias_type_checker,
            opt_in::opt_in_usage_type_ref_checker,
            upper_bound::upper_bound_violated_type_checker,
            redundant_nullable::redundant_nullable_checker,
            platform_class_mapped::platform_class_mapped_to_kotlin_type_ref_checker,
            annotation_target::type_annotation_checker,
            projection_relation::projection_relation_checker,
            super::types::definitely_not_nullable::definitely_not_nullable_checker,
            super::types::function_type_parameters::function_type_parameters_checker,
            super::types::array_of_nothing::array_of_nothing_type_checker,
            super::declaration::inline_functions::inline_exposed_less_visible_type_checker,
            super::declaration::context_parameters::contextual_function_type_checker,
            super::types::modifiers::suspend_modifier_checker,
            super::types::modifiers::projection_modifier_checker,
        ],
    }
}
