//! Placeholder for the port of ktlint `SpacingAroundColonRule` (wrapped by detekt as `SpacingAroundColon`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundColon",
            rule_set: RULE_SET,
            description: "Reports spaces around colons",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundColon { meta: meta.clone() }),
    }
}

struct SpacingAroundColon {
    meta: RuleMeta,
}

impl Rule for SpacingAroundColon {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
