//! Placeholder for the port of ktlint `KdocRule` (wrapped by detekt as `Kdoc`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Kdoc",
            rule_set: RULE_SET,
            description: "Only allow KDoc when comments are in a location that can be converted to public documentation",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(Kdoc { meta: meta.clone() }),
    }
}

struct Kdoc {
    meta: RuleMeta,
}

impl Rule for Kdoc {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
