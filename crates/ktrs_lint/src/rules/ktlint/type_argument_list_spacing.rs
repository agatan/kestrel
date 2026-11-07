//! Placeholder for the port of ktlint `TypeArgumentListSpacingRule` (wrapped by detekt as `TypeArgumentListSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeArgumentListSpacing",
            rule_set: RULE_SET,
            description: "Reports spaces in the type reference before a function.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(TypeArgumentListSpacing { meta: meta.clone() }),
    }
}

struct TypeArgumentListSpacing {
    meta: RuleMeta,
}

impl Rule for TypeArgumentListSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
