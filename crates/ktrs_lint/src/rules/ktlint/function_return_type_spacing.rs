//! Placeholder for the port of ktlint `FunctionReturnTypeSpacingRule` (wrapped by detekt as `FunctionReturnTypeSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionReturnTypeSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing between colon and return type.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionReturnTypeSpacing { meta: meta.clone() }),
    }
}

struct FunctionReturnTypeSpacing {
    meta: RuleMeta,
}

impl Rule for FunctionReturnTypeSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
