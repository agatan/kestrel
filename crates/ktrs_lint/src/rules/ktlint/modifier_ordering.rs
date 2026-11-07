//! Placeholder for the port of ktlint `ModifierOrderRule` (wrapped by detekt as `ModifierOrdering`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ModifierOrdering",
            rule_set: RULE_SET,
            description: "Detects modifiers in non default order",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ModifierOrdering { meta: meta.clone() }),
    }
}

struct ModifierOrdering {
    meta: RuleMeta,
}

impl Rule for ModifierOrdering {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
