//! Placeholder for the port of ktlint `WhenEntryBracing` (wrapped by detekt as `WhenEntryBracing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "WhenEntryBracing",
            rule_set: RULE_SET,
            description: "Enforce consistent usages of braces inside the when-statement.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(WhenEntryBracing { meta: meta.clone() }),
    }
}

struct WhenEntryBracing {
    meta: RuleMeta,
}

impl Rule for WhenEntryBracing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
