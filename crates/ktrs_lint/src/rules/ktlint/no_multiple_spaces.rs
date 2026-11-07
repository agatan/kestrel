//! Placeholder for the port of ktlint `NoMultipleSpacesRule` (wrapped by detekt as `NoMultipleSpaces`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoMultipleSpaces",
            rule_set: RULE_SET,
            description: "Reports multiple space usages",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoMultipleSpaces { meta: meta.clone() }),
    }
}

struct NoMultipleSpaces {
    meta: RuleMeta,
}

impl Rule for NoMultipleSpaces {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
