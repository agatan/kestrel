//! Placeholder for the port of ktlint `ChainWrappingRule` (wrapped by detekt as `ChainWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ChainWrapping",
            rule_set: RULE_SET,
            description: "Checks if condition chaining is wrapped right",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ChainWrapping { meta: meta.clone() }),
    }
}

struct ChainWrapping {
    meta: RuleMeta,
}

impl Rule for ChainWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
