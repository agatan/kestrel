//! Placeholder for the port of ktlint `SpacingAroundRangeOperatorRule` (wrapped by detekt as `SpacingAroundRangeOperator`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundRangeOperator",
            rule_set: RULE_SET,
            description: "Reports spaces around range operator",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundRangeOperator { meta: meta.clone() }),
    }
}

struct SpacingAroundRangeOperator {
    meta: RuleMeta,
}

impl Rule for SpacingAroundRangeOperator {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
