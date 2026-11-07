//! detekt `comments` rule set (detekt-rules-comments). Rules requiring type resolution are listed in
//! ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

mod kdoc;
#[cfg(test)]
mod kdoc_harness;
mod util;

mod documentation_over_private_function;
mod documentation_over_private_property;
mod deprecated_block_tag;
mod end_of_sentence_format;
mod outdated_documentation;

/// Providers in detekt's RuleSetProvider order.
pub fn providers() -> Vec<RuleProvider> {
    vec![
        documentation_over_private_function::provider(),
        documentation_over_private_property::provider(),
        deprecated_block_tag::provider(),
        end_of_sentence_format::provider(),
        outdated_documentation::provider(),
    ]
}
