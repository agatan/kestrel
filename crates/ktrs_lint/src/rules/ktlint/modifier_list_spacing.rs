//! Placeholder for the port of ktlint `ModifierListSpacingRule` (wrapped by detekt as `ModifierListSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ModifierListSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing between the modifiers in and after the last modifier in a modifier list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ModifierListSpacing { meta: meta.clone() }),
    }
}

struct ModifierListSpacing {
    meta: RuleMeta,
}

impl Rule for ModifierListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
