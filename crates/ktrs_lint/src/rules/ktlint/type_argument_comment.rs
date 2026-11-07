//! Placeholder for the port of ktlint `TypeArgumentCommentRule` (wrapped by detekt as `TypeArgumentComment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeArgumentComment",
            rule_set: RULE_SET,
            description: "Detect discouraged type argument comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(TypeArgumentComment { meta: meta.clone() }),
    }
}

struct TypeArgumentComment {
    meta: RuleMeta,
}

impl Rule for TypeArgumentComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
