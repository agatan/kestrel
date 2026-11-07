//! Placeholder for the port of ktlint `SpacingAroundKeywordRule` (wrapped by detekt as `SpacingAroundKeyword`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundKeyword",
            rule_set: RULE_SET,
            description: "Reports spaces around keywords",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundKeyword { meta: meta.clone() }),
    }
}

struct SpacingAroundKeyword {
    meta: RuleMeta,
}

impl Rule for SpacingAroundKeyword {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
