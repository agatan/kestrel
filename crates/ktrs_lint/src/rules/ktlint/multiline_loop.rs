//! Placeholder for the port of ktlint `MultilineLoopRule` (wrapped by detekt as `MultilineLoop`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultilineLoop",
            rule_set: RULE_SET,
            description: "Detects multiline loop statements without braces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(MultilineLoop { meta: meta.clone() }),
    }
}

struct MultilineLoop {
    meta: RuleMeta,
}

impl Rule for MultilineLoop {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
