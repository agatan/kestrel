//! Placeholder for the port of ktlint `ContextReceiverWrappingRule` (wrapped by detekt as `ContextReceiverMapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ContextReceiverMapping",
            rule_set: RULE_SET,
            description: "Reports mis-indented code",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ContextReceiverMapping { meta: meta.clone() }),
    }
}

struct ContextReceiverMapping {
    meta: RuleMeta,
}

impl Rule for ContextReceiverMapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
