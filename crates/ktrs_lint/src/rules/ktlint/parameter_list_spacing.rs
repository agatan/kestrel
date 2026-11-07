//! Placeholder for the port of ktlint `ParameterListSpacingRule` (wrapped by detekt as `ParameterListSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterListSpacing",
            rule_set: RULE_SET,
            description: "Ensure consistent spacing inside the parameter list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ParameterListSpacing { meta: meta.clone() }),
    }
}

struct ParameterListSpacing {
    meta: RuleMeta,
}

impl Rule for ParameterListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
