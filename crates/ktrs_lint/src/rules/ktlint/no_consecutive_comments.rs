//! Placeholder for the port of ktlint `NoConsecutiveCommentsRule` (wrapped by detekt as `NoConsecutiveComments`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoConsecutiveComments",
            rule_set: RULE_SET,
            description: "Disallow consecutive comments in most cases.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NoConsecutiveComments { meta: meta.clone() }),
    }
}

struct NoConsecutiveComments {
    meta: RuleMeta,
}

impl Rule for NoConsecutiveComments {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
