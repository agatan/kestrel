//! Placeholder for the port of ktlint `SpacingAroundDoubleColonRule` (wrapped by detekt as `SpacingAroundDoubleColon`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundDoubleColon",
            rule_set: RULE_SET,
            description: "Reports spaces around double colons",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundDoubleColon { meta: meta.clone() }),
    }
}

struct SpacingAroundDoubleColon {
    meta: RuleMeta,
}

impl Rule for SpacingAroundDoubleColon {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
