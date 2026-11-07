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
mod wrong_equals_type_parameter;

/// Rules in detekt's `PotentialBugProvider` order (rules requiring type resolution are not ported).
pub fn providers() -> Vec<RuleProvider> {
    vec![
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
    ]
}
