//! Built-in rules. Each rule set lives in its own module exposing `providers()`.

use crate::rule::RuleProvider;

pub mod detekt;
pub mod ktlint;

/// All built-in rule providers (detekt rule sets + ktlint wrapper).
pub fn all() -> Vec<RuleProvider> {
    let mut v = Vec::new();
    v.extend(detekt::providers());
    v.extend(ktlint::providers());
    v
}
