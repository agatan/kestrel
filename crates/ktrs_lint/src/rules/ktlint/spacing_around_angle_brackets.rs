//! Placeholder for the port of ktlint `SpacingAroundAngleBracketsRule` (wrapped by detekt as `SpacingAroundAngleBrackets`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundAngleBrackets",
            rule_set: RULE_SET,
            description: "Reports spaces around angle brackets",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundAngleBrackets { meta: meta.clone() }),
    }
}

struct SpacingAroundAngleBrackets {
    meta: RuleMeta,
}

impl Rule for SpacingAroundAngleBrackets {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
