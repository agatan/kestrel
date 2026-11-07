//! Placeholder for the port of ktlint `BackingPropertyNamingRule` (wrapped by detekt as `BackingPropertyNaming`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BackingPropertyNaming",
            rule_set: RULE_SET,
            description: "Reports incorrect property name.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(BackingPropertyNaming { meta: meta.clone() }),
    }
}

struct BackingPropertyNaming {
    meta: RuleMeta,
}

impl Rule for BackingPropertyNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
