//! Placeholder for the port of ktlint `ValueParameterCommentRule` (wrapped by detekt as `ValueParameterComment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ValueParameterComment",
            rule_set: RULE_SET,
            description: "Detect discouraged value parameter comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ValueParameterComment { meta: meta.clone() }),
    }
}

struct ValueParameterComment {
    meta: RuleMeta,
}

impl Rule for ValueParameterComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
