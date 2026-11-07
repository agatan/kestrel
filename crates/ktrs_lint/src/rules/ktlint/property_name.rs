//! Placeholder for the port of ktlint `PropertyNamingRule` (wrapped by detekt as `PropertyName`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PropertyName",
            rule_set: RULE_SET,
            description: "Reports incorrect property name.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(PropertyName { meta: meta.clone() }),
    }
}

struct PropertyName {
    meta: RuleMeta,
}

impl Rule for PropertyName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
