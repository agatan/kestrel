//! Placeholder for the port of ktlint `BlankLineBetweenWhenConditions` (wrapped by detekt as `BlankLineBetweenWhenConditions`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BlankLineBetweenWhenConditions",
            rule_set: RULE_SET,
            description: "Consistently add or remove blank lines between when-conditions in a when-statement",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(BlankLineBetweenWhenConditions { meta: meta.clone() }),
    }
}

struct BlankLineBetweenWhenConditions {
    meta: RuleMeta,
}

impl Rule for BlankLineBetweenWhenConditions {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
