//! Placeholder for the port of ktlint `SpacingAroundUnaryOperatorRule` (wrapped by detekt as `SpacingAroundUnaryOperator`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundUnaryOperator",
            rule_set: RULE_SET,
            description: "Reports spaces around unary operator",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundUnaryOperator { meta: meta.clone() }),
    }
}

struct SpacingAroundUnaryOperator {
    meta: RuleMeta,
}

impl Rule for SpacingAroundUnaryOperator {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
