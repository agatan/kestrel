//! Placeholder for the port of ktlint `IfElseBracingRule` (wrapped by detekt as `IfElseBracing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IfElseBracing",
            rule_set: RULE_SET,
            description: "All branches must be wrapped in curly braces if any branches are wrapped.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(IfElseBracing { meta: meta.clone() }),
    }
}

struct IfElseBracing {
    meta: RuleMeta,
}

impl Rule for IfElseBracing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
