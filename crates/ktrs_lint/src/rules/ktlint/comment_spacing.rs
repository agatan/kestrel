//! Placeholder for the port of ktlint `CommentSpacingRule` (wrapped by detekt as `CommentSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CommentSpacing",
            rule_set: RULE_SET,
            description: "Checks if comments have the right spacing",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(CommentSpacing { meta: meta.clone() }),
    }
}

struct CommentSpacing {
    meta: RuleMeta,
}

impl Rule for CommentSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
