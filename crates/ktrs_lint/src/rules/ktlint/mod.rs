//! Ports of ktlint standard rules as wrapped by detekt's `detekt-rules-ktlint-wrapper`
//! (rule set id `ktlint`).

use crate::rule::RuleProvider;

pub fn providers() -> Vec<RuleProvider> {
    Vec::new()
}
