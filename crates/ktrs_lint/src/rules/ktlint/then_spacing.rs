//! Placeholder for the port of ktlint `ThenSpacingRule` (wrapped by detekt as `ThenSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ThenSpacing",
            rule_set: RULE_SET,
            description: "Enforces consistent spacing around the `then` block in an `if`-statement",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ThenSpacing { meta: meta.clone() }),
    }
}

struct ThenSpacing {
    meta: RuleMeta,
}

impl Rule for ThenSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
