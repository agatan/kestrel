//! Ports of detekt's built-in rule sets. Each rule set is a submodule exposing
//! `providers()`.

use crate::rule::RuleProvider;

pub mod comments;
pub mod common;
pub mod complexity;
pub mod coroutines;
pub mod empty_blocks;
pub mod exceptions;
pub mod naming;
pub mod performance;
pub mod potential_bugs;
pub mod style;

#[cfg(test)]
pub mod test_util;
pub mod typed_util;

pub fn providers() -> Vec<RuleProvider> {
    let mut v = Vec::new();
    v.extend(comments::providers());
    v.extend(complexity::providers());
    v.extend(coroutines::providers());
    v.extend(empty_blocks::providers());
    v.extend(exceptions::providers());
    v.extend(naming::providers());
    v.extend(performance::providers());
    v.extend(potential_bugs::providers());
    v.extend(style::providers());
    v
}
