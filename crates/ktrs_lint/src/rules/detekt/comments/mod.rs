//! detekt `comments` rule set (detekt-rules-comments). Rules requiring type resolution are listed in
//! ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

pub(crate) mod kdoc;
pub(crate) mod util;

mod documentation_over_private_function;
mod documentation_over_private_property;
mod deprecated_block_tag;
mod end_of_sentence_format;
mod outdated_documentation;
mod undocumented_public_class;
mod undocumented_public_function;
mod undocumented_public_property;
mod absent_or_wrong_file_license;
mod kdoc_references_non_public_property;

/// Providers in detekt's RuleSetProvider order.
pub fn providers() -> Vec<RuleProvider> {
    vec![
        documentation_over_private_function::provider(),
        documentation_over_private_property::provider(),
        deprecated_block_tag::provider(),
        end_of_sentence_format::provider(),
        outdated_documentation::provider(),
        undocumented_public_class::provider(),
        undocumented_public_function::provider(),
        undocumented_public_property::provider(),
        absent_or_wrong_file_license::provider(),
        kdoc_references_non_public_property::provider(),
    ]
}
