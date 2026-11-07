//! Placeholder for the port of ktlint `MultiLineIfElseRule` (wrapped by detekt as `MultiLineIfElse`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultiLineIfElse",
            rule_set: RULE_SET,
            description: "Detects multiline if-else statements without braces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(MultiLineIfElse { meta: meta.clone() }),
    }
}

struct MultiLineIfElse {
    meta: RuleMeta,
}

impl Rule for MultiLineIfElse {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
