//! Placeholder for the port of ktlint `CommentWrappingRule` (wrapped by detekt as `CommentWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "CommentWrapping",
            rule_set: RULE_SET,
            description: "Reports mis-indented code",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(CommentWrapping { meta: meta.clone() }),
    }
}

struct CommentWrapping {
    meta: RuleMeta,
}

impl Rule for CommentWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
