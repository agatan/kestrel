//! Placeholder for the port of ktlint `FunctionTypeReferenceSpacingRule` (wrapped by detekt as `FunctionTypeReferenceSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionTypeReferenceSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing before and after the angle brackets of a type argument list.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionTypeReferenceSpacing { meta: meta.clone() }),
    }
}

struct FunctionTypeReferenceSpacing {
    meta: RuleMeta,
}

impl Rule for FunctionTypeReferenceSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
