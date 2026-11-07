//! Placeholder for the port of ktlint `NullableTypeSpacingRule` (wrapped by detekt as `NullableTypeSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NullableTypeSpacing",
            rule_set: RULE_SET,
            description: "Ensure no spaces in nullable type.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NullableTypeSpacing { meta: meta.clone() }),
    }
}

struct NullableTypeSpacing {
    meta: RuleMeta,
}

impl Rule for NullableTypeSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
