//! Placeholder for the port of ktlint `NoLineBreakBeforeAssignmentRule` (wrapped by detekt as `NoLineBreakBeforeAssignment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoLineBreakBeforeAssignment",
            rule_set: RULE_SET,
            description: "Reports line breaks before assignment",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoLineBreakBeforeAssignment { meta: meta.clone() }),
    }
}

struct NoLineBreakBeforeAssignment {
    meta: RuleMeta,
}

impl Rule for NoLineBreakBeforeAssignment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
