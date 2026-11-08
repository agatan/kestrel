//! detekt rule set port.

use crate::rule::RuleProvider;

mod equals_always_returns_true_or_false;
mod equals_with_hash_code_exist;
mod explicit_garbage_collection_call;
mod invalid_range;
mod iterator_has_next_calls_next_method;
mod iterator_not_throwing_no_such_element_exception;
mod lateinit_usage;
mod missing_package_declaration;
mod unconditional_jump_statement_in_loop;
mod useless_postfix_expression;
mod util;

// Rules requiring type resolution.
mod dont_downcast_collection_types;
mod char_array_to_string_call;
mod nullable_to_string_call;
mod unnecessary_not_null_check;
mod exit_outside_main;
mod cast_nullable_to_non_nullable_type;
mod cast_to_nullable_type;
mod unused_unary_operator;
mod ignored_return_value;
mod unreachable_catch_block;
mod double_mutability_for_collection;
mod avoid_referential_equality;
mod has_platform_type;
mod implicit_default_locale;
mod map_get_with_not_null_assertion_operator;
mod unsafe_cast;
mod unsafe_call_on_nullable_type;
mod deprecation;
mod unnecessary_not_null_operator;
mod unnecessary_safe_call;
mod unreachable_code;
mod wrong_equals_type_parameter;

/// Rules in detekt's `PotentialBugProvider` order .
mod missing_use_call;
mod null_check_on_mutable_property;
mod unnamed_parameter_use;

pub fn providers() -> Vec<RuleProvider> {
    vec![
        missing_use_call::provider(),
        null_check_on_mutable_property::provider(),
        unnamed_parameter_use::provider(),

        else_case_instead_of_exhaustive_when::provider(),
        implicit_unit_return_type::provider(),
        missing_super_call::provider(),
        property_used_before_declaration::provider(),

        equals_always_returns_true_or_false::provider(),
        equals_with_hash_code_exist::provider(),
        explicit_garbage_collection_call::provider(),
        invalid_range::provider(),
        iterator_has_next_calls_next_method::provider(),
        iterator_not_throwing_no_such_element_exception::provider(),
        lateinit_usage::provider(),
        missing_package_declaration::provider(),
        unconditional_jump_statement_in_loop::provider(),
        useless_postfix_expression::provider(),
        wrong_equals_type_parameter::provider(),
        deprecation::provider(),
        unnecessary_not_null_operator::provider(),
        unnecessary_safe_call::provider(),
        unreachable_code::provider(),
        unsafe_call_on_nullable_type::provider(),
        unsafe_cast::provider(),
        map_get_with_not_null_assertion_operator::provider(),
        implicit_default_locale::provider(),
        has_platform_type::provider(),
        avoid_referential_equality::provider(),
        double_mutability_for_collection::provider(),
        unreachable_catch_block::provider(),
        ignored_return_value::provider(),
        unused_unary_operator::provider(),
        cast_to_nullable_type::provider(),
        cast_nullable_to_non_nullable_type::provider(),
        exit_outside_main::provider(),
        unnecessary_not_null_check::provider(),
        nullable_to_string_call::provider(),
        char_array_to_string_call::provider(),
        dont_downcast_collection_types::provider(),
    ]
}

mod else_case_instead_of_exhaustive_when;
mod implicit_unit_return_type;
mod missing_super_call;
mod property_used_before_declaration;
