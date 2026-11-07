//! Placeholder for the port of ktlint `ValueArgumentCommentRule` (wrapped by detekt as `ValueArgumentComment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ValueArgumentComment",
            rule_set: RULE_SET,
            description: "Detect discouraged value argument comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ValueArgumentComment { meta: meta.clone() }),
    }
}

struct ValueArgumentComment {
    meta: RuleMeta,
}

impl Rule for ValueArgumentComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
