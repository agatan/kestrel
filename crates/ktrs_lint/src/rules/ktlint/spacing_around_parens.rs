//! Placeholder for the port of ktlint `SpacingAroundParensRule` (wrapped by detekt as `SpacingAroundParens`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundParens",
            rule_set: RULE_SET,
            description: "Reports spaces around parentheses",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundParens { meta: meta.clone() }),
    }
}

struct SpacingAroundParens {
    meta: RuleMeta,
}

impl Rule for SpacingAroundParens {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
