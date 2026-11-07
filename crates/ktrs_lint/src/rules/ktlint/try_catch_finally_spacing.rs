//! Placeholder for the port of ktlint `TryCatchFinallySpacingRule` (wrapped by detekt as `TryCatchFinallySpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TryCatchFinallySpacing",
            rule_set: RULE_SET,
            description: "Enforce consistent spacing in try-catch-finally blocks.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(TryCatchFinallySpacing { meta: meta.clone() }),
    }
}

struct TryCatchFinallySpacing {
    meta: RuleMeta,
}

impl Rule for TryCatchFinallySpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
