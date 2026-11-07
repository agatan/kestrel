//! Placeholder for the port of ktlint `NoLineBreakAfterElseRule` (wrapped by detekt as `NoLineBreakAfterElse`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoLineBreakAfterElse",
            rule_set: RULE_SET,
            description: "Reports line breaks after else",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoLineBreakAfterElse { meta: meta.clone() }),
    }
}

struct NoLineBreakAfterElse {
    meta: RuleMeta,
}

impl Rule for NoLineBreakAfterElse {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
