//! Placeholder for the port of ktlint `BlockCommentInitialStarAlignmentRule` (wrapped by detekt as `BlockCommentInitialStarAlignment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BlockCommentInitialStarAlignment",
            rule_set: RULE_SET,
            description: "Detect the alignment of the initial star in a block comment.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(BlockCommentInitialStarAlignment { meta: meta.clone() }),
    }
}

struct BlockCommentInitialStarAlignment {
    meta: RuleMeta,
}

impl Rule for BlockCommentInitialStarAlignment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
