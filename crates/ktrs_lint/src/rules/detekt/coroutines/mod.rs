//! detekt `coroutines` rule set (detekt-rules-coroutines). Rules requiring type resolution are
//! listed in ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

mod global_coroutine_usage;

pub fn providers() -> Vec<RuleProvider> {
    vec![global_coroutine_usage::provider()]
}
