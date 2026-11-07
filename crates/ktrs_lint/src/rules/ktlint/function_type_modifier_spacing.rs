//! Placeholder for the port of ktlint `FunctionTypeModifierSpacingRule` (wrapped by detekt as `FunctionTypeModifierSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionTypeModifierSpacing",
            rule_set: RULE_SET,
            description: "Enforce a single whitespace between the modifier list and the function type.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionTypeModifierSpacing { meta: meta.clone() }),
    }
}

struct FunctionTypeModifierSpacing {
    meta: RuleMeta,
}

impl Rule for FunctionTypeModifierSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
