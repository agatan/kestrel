//! detekt `coroutines` rule set (detekt-rules-coroutines). Rules requiring type resolution are
//! listed in ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

mod global_coroutine_usage;

// Rules requiring type resolution.
mod suspend_fun_with_coroutine_scope_receiver;
mod sleep_instead_of_delay;
mod redundant_suspend_modifier;
mod inject_dispatcher;
mod suspend_fun_with_flow_return_type;

mod coroutine_launched_in_test_without_run_test;
mod suspend_fun_swallowed_cancellation;
mod suspend_fun_in_finally_section;

pub fn providers() -> Vec<RuleProvider> {
    vec![
        coroutine_launched_in_test_without_run_test::provider(),
        suspend_fun_swallowed_cancellation::provider(),
        suspend_fun_in_finally_section::provider(),

        global_coroutine_usage::provider(),
        suspend_fun_with_flow_return_type::provider(),
        inject_dispatcher::provider(),
        redundant_suspend_modifier::provider(),
        sleep_instead_of_delay::provider(),
        suspend_fun_with_coroutine_scope_receiver::provider(),
    ]
}
