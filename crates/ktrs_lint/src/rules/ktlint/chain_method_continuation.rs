//! Placeholder for the port of ktlint `ChainMethodContinuationRule` (wrapped by detekt as `ChainMethodContinuation`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ChainMethodContinuation",
            rule_set: RULE_SET,
            description: "Checks if condition chaining is wrapped right",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ChainMethodContinuation { meta: meta.clone() }),
    }
}

struct ChainMethodContinuation {
    meta: RuleMeta,
}

impl Rule for ChainMethodContinuation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
