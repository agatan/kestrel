//! Placeholder for the port of ktlint `NoEmptyFirstLineInMethodBlockRule` (wrapped by detekt as `NoEmptyFirstLineInMethodBlock`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyFirstLineInMethodBlock",
            rule_set: RULE_SET,
            description: "Reports methods that have an empty first line.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyFirstLineInMethodBlock { meta: meta.clone() }),
    }
}

struct NoEmptyFirstLineInMethodBlock {
    meta: RuleMeta,
}

impl Rule for NoEmptyFirstLineInMethodBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
