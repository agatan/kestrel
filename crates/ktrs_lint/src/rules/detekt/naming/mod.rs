//! detekt `naming` rule set (detekt-rules-naming). Rules requiring type resolution are listed in
//! ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

mod class_naming;
mod constructor_parameter_naming;
mod enum_naming;
mod forbidden_class_name;
mod function_name_max_length;
mod function_name_min_length;
mod function_naming;
mod function_parameter_naming;
mod invalid_package_declaration;
mod lambda_parameter_naming;
mod matching_declaration_name;
mod object_property_naming;
mod package_naming;
mod top_level_property_naming;
mod util;
mod variable_max_length;
mod variable_min_length;
mod variable_naming;

// Rules requiring type resolution.
mod non_boolean_property_prefixed_with_is;
mod boolean_property_naming;
mod no_name_shadowing;
mod member_name_equals_class_name;

pub fn providers() -> Vec<RuleProvider> {
    vec![
        matching_declaration_name::provider(),
        invalid_package_declaration::provider(),
        top_level_property_naming::provider(),
        lambda_parameter_naming::provider(),
        constructor_parameter_naming::provider(),
        forbidden_class_name::provider(),
        class_naming::provider(),
        package_naming::provider(),
        enum_naming::provider(),
        object_property_naming::provider(),
        function_parameter_naming::provider(),
        function_naming::provider(),
        function_name_min_length::provider(),
        function_name_max_length::provider(),
        variable_max_length::provider(),
        variable_min_length::provider(),
        variable_naming::provider(),
        member_name_equals_class_name::provider(),
        no_name_shadowing::provider(),
        boolean_property_naming::provider(),
        non_boolean_property_prefixed_with_is::provider(),
    ]
}
