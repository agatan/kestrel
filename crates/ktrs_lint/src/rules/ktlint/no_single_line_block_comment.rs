//! Placeholder for the port of ktlint `NoSingleLineBlockCommentRule` (wrapped by detekt as `NoSingleLineBlockComment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoSingleLineBlockComment",
            rule_set: RULE_SET,
            description: "Reports single block line comments",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoSingleLineBlockComment { meta: meta.clone() }),
    }
}

struct NoSingleLineBlockComment {
    meta: RuleMeta,
}

impl Rule for NoSingleLineBlockComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
