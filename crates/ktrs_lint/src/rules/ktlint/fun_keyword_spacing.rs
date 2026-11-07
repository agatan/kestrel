//! Placeholder for the port of ktlint `FunKeywordSpacingRule` (wrapped by detekt as `FunKeywordSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunKeywordSpacing",
            rule_set: RULE_SET,
            description: "Checks the spacing after the fun keyword.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunKeywordSpacing { meta: meta.clone() }),
    }
}

struct FunKeywordSpacing {
    meta: RuleMeta,
}

impl Rule for FunKeywordSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
