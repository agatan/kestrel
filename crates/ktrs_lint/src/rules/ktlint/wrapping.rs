//! Placeholder for the port of ktlint `WrappingRule` (wrapped by detekt as `Wrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Wrapping",
            rule_set: RULE_SET,
            description: "Reports missing newlines (e.g. between parentheses of a multi-line function call",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(Wrapping { meta: meta.clone() }),
    }
}

struct Wrapping {
    meta: RuleMeta,
}

impl Rule for Wrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
