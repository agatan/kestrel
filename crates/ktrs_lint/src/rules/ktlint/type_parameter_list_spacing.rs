//! Placeholder for the port of ktlint `TypeParameterListSpacingRule` (wrapped by detekt as `TypeParameterListSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeParameterListSpacing",
            rule_set: RULE_SET,
            description: "Check spacing after a type parameter list in function and class declarations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(TypeParameterListSpacing { meta: meta.clone() }),
    }
}

struct TypeParameterListSpacing {
    meta: RuleMeta,
}

impl Rule for TypeParameterListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
