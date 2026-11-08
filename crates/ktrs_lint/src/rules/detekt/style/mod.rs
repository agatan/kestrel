//! detekt `style` rule set (detekt-rules-style). Rules requiring type resolution are listed in
//! ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

pub(crate) mod util_part1;
pub(crate) mod util_part2;
pub(crate) mod util_part3;

mod cascading_call_wrapping;
mod class_ordering;
mod collapsible_if_statements;
mod destructuring_declaration_with_too_many_entries;
mod return_count;
mod throws_count;
mod trim_multiline_raw_string;
mod new_line_at_end_of_file;
mod wildcard_import;
mod max_line_length;
mod trailing_whitespace;
mod no_tabs;
mod equals_on_signature_line;
mod equals_null_call;
mod forbidden_comment;
mod forbidden_import;
mod forbidden_suppress;
mod function_only_returning_constant;
mod spacing_after_package_and_imports;
mod loop_with_too_many_jump_statements;
mod safe_cast;
mod unnecessary_parentheses;
mod unnecessary_inheritance;
mod utility_class_with_public_constructor;
mod optional_abstract_keyword;
mod protected_member_in_final_class;
mod serial_version_uid_in_serializable_class;
mod magic_number;
mod modifier_order;
mod data_class_contains_functions;
mod data_class_should_be_immutable;
mod unused_parameter;
mod unused_private_class;
mod expression_body_syntax;
mod nested_classes_visibility;
mod redundant_visibility_modifier;
mod range_until_instead_of_range_to;
mod may_be_constant;
mod braces_on_if_statements;
mod braces_on_when_statements;
mod mandatory_braces_loops;
mod explicit_it_lambda_multiple_parameters;
mod explicit_it_lambda_parameter;
mod underscores_in_numeric_literals;
mod use_if_instead_of_when;
mod redundant_constructor_keyword;
mod use_array_literals_in_annotations;
mod multiline_raw_string_indentation;
mod string_should_be_raw_string;
mod unnecessary_backticks;
mod also_could_be_apply;
mod double_negative_lambda;
mod use_let;

// Rules requiring type resolution.
mod use_sum_of_instead_of_flat_map_size;
mod nullable_boolean_check;
mod use_empty_counterpart;
mod unused_import;
mod can_be_non_nullable;
mod unnecessary_fully_qualified_name;
mod unused_private_property;
mod unused_private_function;
mod abstract_class_can_be_interface;
mod object_literal_to_lambda;
mod unused_variable;
mod abstract_class_can_be_concrete_class;
mod var_could_be_val;
mod redundant_higher_order_map_usage;
mod unnecessary_filter;
mod unnecessary_apply;
mod optional_unit;
mod explicit_collection_element_access_method;
mod unnecessary_any;
mod unnecessary_let;
mod unnecessary_braces_around_trailing_lambda;
mod use_is_null_or_empty;
mod forbidden_void;
mod use_or_empty;
mod redundant_explicit_type;
mod use_any_or_none_instead_of_find;
mod useless_call_on_not_null;
mod use_check_or_error;
mod use_require;
mod use_require_not_null;
mod use_check_not_null;

mod double_negative_expression;

mod multiline_lambda_it_parameter;

mod forbidden_annotation;
mod forbidden_method_call;
mod max_chained_calls_on_same_line;
mod use_if_empty_or_if_blank;
mod unnecessary_reversed;
mod use_data_class;

mod forbidden_named_param;

/// Providers in detekt's RuleSetProvider order.
pub fn providers() -> Vec<RuleProvider> {
    vec![
        forbidden_opt_in::provider(),
        unnecessary_inner_class::provider(),
        forbidden_annotation::provider(),
        forbidden_method_call::provider(),
        max_chained_calls_on_same_line::provider(),
        use_if_empty_or_if_blank::provider(),
        unnecessary_reversed::provider(),
        use_data_class::provider(),
        forbidden_named_param::provider(),
        multiline_lambda_it_parameter::provider(),
        double_negative_expression::provider(),
        cascading_call_wrapping::provider(),
        class_ordering::provider(),
        collapsible_if_statements::provider(),
        destructuring_declaration_with_too_many_entries::provider(),
        return_count::provider(),
        throws_count::provider(),
        trim_multiline_raw_string::provider(),
        new_line_at_end_of_file::provider(),
        wildcard_import::provider(),
        max_line_length::provider(),
        trailing_whitespace::provider(),
        no_tabs::provider(),
        equals_on_signature_line::provider(),
        equals_null_call::provider(),
        forbidden_comment::provider(),
        forbidden_import::provider(),
        forbidden_suppress::provider(),
        function_only_returning_constant::provider(),
        spacing_after_package_and_imports::provider(),
        loop_with_too_many_jump_statements::provider(),
        safe_cast::provider(),
        unnecessary_parentheses::provider(),
        unnecessary_inheritance::provider(),
        utility_class_with_public_constructor::provider(),
        optional_abstract_keyword::provider(),
        protected_member_in_final_class::provider(),
        serial_version_uid_in_serializable_class::provider(),
        magic_number::provider(),
        modifier_order::provider(),
        data_class_contains_functions::provider(),
        data_class_should_be_immutable::provider(),
        unused_parameter::provider(),
        unused_private_class::provider(),
        expression_body_syntax::provider(),
        nested_classes_visibility::provider(),
        redundant_visibility_modifier::provider(),
        range_until_instead_of_range_to::provider(),
        may_be_constant::provider(),
        braces_on_if_statements::provider(),
        braces_on_when_statements::provider(),
        mandatory_braces_loops::provider(),
        explicit_it_lambda_multiple_parameters::provider(),
        explicit_it_lambda_parameter::provider(),
        underscores_in_numeric_literals::provider(),
        use_if_instead_of_when::provider(),
        redundant_constructor_keyword::provider(),
        use_array_literals_in_annotations::provider(),
        multiline_raw_string_indentation::provider(),
        string_should_be_raw_string::provider(),
        unnecessary_backticks::provider(),
        also_could_be_apply::provider(),
        double_negative_lambda::provider(),
        use_let::provider(),
        use_check_not_null::provider(),
        use_require_not_null::provider(),
        use_require::provider(),
        use_check_or_error::provider(),
        useless_call_on_not_null::provider(),
        use_any_or_none_instead_of_find::provider(),
        use_or_empty::provider(),
        redundant_explicit_type::provider(),
        forbidden_void::provider(),
        use_is_null_or_empty::provider(),
        unnecessary_apply::provider(),
        optional_unit::provider(),
        explicit_collection_element_access_method::provider(),
        unnecessary_any::provider(),
        unnecessary_let::provider(),
        unnecessary_braces_around_trailing_lambda::provider(),
        unnecessary_filter::provider(),
        redundant_higher_order_map_usage::provider(),
        var_could_be_val::provider(),
        abstract_class_can_be_concrete_class::provider(),
        unused_variable::provider(),
        object_literal_to_lambda::provider(),
        abstract_class_can_be_interface::provider(),
        unused_private_function::provider(),
        unused_import::provider(),
        unused_private_property::provider(),
        use_empty_counterpart::provider(),
        nullable_boolean_check::provider(),
        use_sum_of_instead_of_flat_map_size::provider(),
        can_be_non_nullable::provider(),
        unnecessary_fully_qualified_name::provider(),
    ]
}

mod forbidden_opt_in;
mod unnecessary_inner_class;
