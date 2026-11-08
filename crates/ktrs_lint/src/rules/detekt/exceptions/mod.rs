//! detekt rule set port.

use crate::rule::RuleProvider;

mod exception_raised_in_unexpected_location;
mod not_implemented_declaration;
mod print_stack_trace;
mod rethrow_caught_exception;
mod swallowed_exception;
mod throwing_exception_from_finally;
mod throwing_exception_in_main;
mod throwing_exceptions_without_message_or_cause;
mod throwing_new_instance_of_same_exception;
mod too_generic_exception_caught;
mod too_generic_exception_thrown;
mod util;

// Rules requiring type resolution.
mod error_usage_with_throwable;
mod object_extends_throwable;
mod instance_of_check_for_exception;
mod return_from_finally;

/// Rules in detekt's `ExceptionsProvider` order (rules requiring type resolution are not ported).
pub fn providers() -> Vec<RuleProvider> {
    vec![
        too_generic_exception_caught::provider(),
        exception_raised_in_unexpected_location::provider(),
        too_generic_exception_thrown::provider(),
        not_implemented_declaration::provider(),
        print_stack_trace::provider(),
        throwing_exceptions_without_message_or_cause::provider(),
        throwing_exception_from_finally::provider(),
        throwing_exception_in_main::provider(),
        rethrow_caught_exception::provider(),
        throwing_new_instance_of_same_exception::provider(),
        swallowed_exception::provider(),
        return_from_finally::provider(),
        instance_of_check_for_exception::provider(),
        object_extends_throwable::provider(),
        error_usage_with_throwable::provider(),
    ]
}
