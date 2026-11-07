//! Ports of ktlint standard rules as wrapped by detekt's `detekt-rules-ktlint-wrapper`
//! (rule set id `ktlint`). One module per detekt wrapper rule; see `common` for the settings
//! the wrapper passes to ktlint.

use crate::rule::RuleProvider;

pub mod common;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod robustness_tests;

pub mod annotation_on_separate_line;
pub mod annotation_spacing;
pub mod argument_list_wrapping;
pub mod backing_property_naming;
pub mod binary_expression_wrapping;
pub mod blank_line_before_declaration;
pub mod blank_line_between_when_conditions;
pub mod block_comment_initial_star_alignment;
pub mod chain_method_continuation;
pub mod chain_wrapping;
pub mod class_name;
pub mod class_signature;
pub mod comment_spacing;
pub mod comment_wrapping;
pub mod condition_wrapping;
pub mod context_receiver_list_wrapping;
pub mod context_receiver_mapping;
pub mod enum_entry_name_case;
pub mod enum_wrapping;
pub mod expression_operand_wrapping;
pub mod filename;
pub mod final_newline;
pub mod fun_keyword_spacing;
pub mod function_expression_body;
pub mod function_literal;
pub mod function_name;
pub mod function_return_type_spacing;
pub mod function_signature;
pub mod function_start_of_body_spacing;
pub mod function_type_modifier_spacing;
pub mod function_type_reference_spacing;
pub mod if_else_bracing;
pub mod if_else_wrapping;
pub mod import_ordering;
pub mod indentation;
pub mod kdoc;
pub mod kdoc_wrapping;
pub mod maximum_line_length;
pub mod mixed_condition_operators;
pub mod modifier_list_spacing;
pub mod modifier_ordering;
pub mod multi_line_if_else;
pub mod multiline_expression_wrapping;
pub mod multiline_loop;
pub mod no_blank_line_before_rbrace;
pub mod no_blank_line_in_list;
pub mod no_blank_lines_in_chained_method_calls;
pub mod no_consecutive_blank_lines;
pub mod no_consecutive_comments;
pub mod no_empty_class_body;
pub mod no_empty_file;
pub mod no_empty_first_line_in_class_body;
pub mod no_empty_first_line_in_method_block;
pub mod no_line_break_after_else;
pub mod no_line_break_before_assignment;
pub mod no_multiple_spaces;
pub mod no_semicolons;
pub mod no_single_line_block_comment;
pub mod no_trailing_spaces;
pub mod no_unit_return;
pub mod no_unused_imports;
pub mod no_wildcard_imports;
pub mod nullable_type_spacing;
pub mod package_name;
pub mod parameter_list_spacing;
pub mod parameter_list_wrapping;
pub mod parameter_wrapping;
pub mod property_name;
pub mod property_wrapping;
pub mod spacing_around_angle_brackets;
pub mod spacing_around_colon;
pub mod spacing_around_comma;
pub mod spacing_around_curly;
pub mod spacing_around_dot;
pub mod spacing_around_double_colon;
pub mod spacing_around_keyword;
pub mod spacing_around_operators;
pub mod spacing_around_parens;
pub mod spacing_around_range_operator;
pub mod spacing_around_square_brackets;
pub mod spacing_around_unary_operator;
pub mod spacing_between_declarations_with_annotations;
pub mod spacing_between_declarations_with_comments;
pub mod spacing_between_function_name_and_opening_parenthesis;
pub mod statement_wrapping;
pub mod string_template;
pub mod string_template_indent;
pub mod then_spacing;
pub mod trailing_comma_on_call_site;
pub mod trailing_comma_on_declaration_site;
pub mod try_catch_finally_spacing;
pub mod type_argument_comment;
pub mod type_argument_list_spacing;
pub mod type_parameter_comment;
pub mod type_parameter_list_spacing;
pub mod unnecessary_parentheses_before_trailing_lambda;
pub mod value_argument_comment;
pub mod value_parameter_comment;
pub mod when_entry_bracing;
pub mod wrapping;

pub fn providers() -> Vec<RuleProvider> {
    vec![
        annotation_on_separate_line::provider(),
        annotation_spacing::provider(),
        argument_list_wrapping::provider(),
        backing_property_naming::provider(),
        binary_expression_wrapping::provider(),
        blank_line_before_declaration::provider(),
        blank_line_between_when_conditions::provider(),
        block_comment_initial_star_alignment::provider(),
        chain_method_continuation::provider(),
        chain_wrapping::provider(),
        class_name::provider(),
        class_signature::provider(),
        comment_spacing::provider(),
        comment_wrapping::provider(),
        condition_wrapping::provider(),
        context_receiver_list_wrapping::provider(),
        context_receiver_mapping::provider(),
        enum_entry_name_case::provider(),
        enum_wrapping::provider(),
        expression_operand_wrapping::provider(),
        filename::provider(),
        final_newline::provider(),
        fun_keyword_spacing::provider(),
        function_expression_body::provider(),
        function_literal::provider(),
        function_name::provider(),
        function_return_type_spacing::provider(),
        function_signature::provider(),
        function_start_of_body_spacing::provider(),
        function_type_modifier_spacing::provider(),
        function_type_reference_spacing::provider(),
        if_else_bracing::provider(),
        if_else_wrapping::provider(),
        import_ordering::provider(),
        indentation::provider(),
        kdoc::provider(),
        kdoc_wrapping::provider(),
        maximum_line_length::provider(),
        mixed_condition_operators::provider(),
        modifier_list_spacing::provider(),
        modifier_ordering::provider(),
        multi_line_if_else::provider(),
        multiline_expression_wrapping::provider(),
        multiline_loop::provider(),
        no_blank_line_before_rbrace::provider(),
        no_blank_line_in_list::provider(),
        no_blank_lines_in_chained_method_calls::provider(),
        no_consecutive_blank_lines::provider(),
        no_consecutive_comments::provider(),
        no_empty_class_body::provider(),
        no_empty_file::provider(),
        no_empty_first_line_in_class_body::provider(),
        no_empty_first_line_in_method_block::provider(),
        no_line_break_after_else::provider(),
        no_line_break_before_assignment::provider(),
        no_multiple_spaces::provider(),
        no_semicolons::provider(),
        no_single_line_block_comment::provider(),
        no_trailing_spaces::provider(),
        no_unit_return::provider(),
        no_unused_imports::provider(),
        no_wildcard_imports::provider(),
        nullable_type_spacing::provider(),
        package_name::provider(),
        parameter_list_spacing::provider(),
        parameter_list_wrapping::provider(),
        parameter_wrapping::provider(),
        property_name::provider(),
        property_wrapping::provider(),
        spacing_around_angle_brackets::provider(),
        spacing_around_colon::provider(),
        spacing_around_comma::provider(),
        spacing_around_curly::provider(),
        spacing_around_dot::provider(),
        spacing_around_double_colon::provider(),
        spacing_around_keyword::provider(),
        spacing_around_operators::provider(),
        spacing_around_parens::provider(),
        spacing_around_range_operator::provider(),
        spacing_around_square_brackets::provider(),
        spacing_around_unary_operator::provider(),
        spacing_between_declarations_with_annotations::provider(),
        spacing_between_declarations_with_comments::provider(),
        spacing_between_function_name_and_opening_parenthesis::provider(),
        statement_wrapping::provider(),
        string_template::provider(),
        string_template_indent::provider(),
        then_spacing::provider(),
        trailing_comma_on_call_site::provider(),
        trailing_comma_on_declaration_site::provider(),
        try_catch_finally_spacing::provider(),
        type_argument_comment::provider(),
        type_argument_list_spacing::provider(),
        type_parameter_comment::provider(),
        type_parameter_list_spacing::provider(),
        unnecessary_parentheses_before_trailing_lambda::provider(),
        value_argument_comment::provider(),
        value_parameter_comment::provider(),
        when_entry_bracing::provider(),
        wrapping::provider(),
    ]
}
