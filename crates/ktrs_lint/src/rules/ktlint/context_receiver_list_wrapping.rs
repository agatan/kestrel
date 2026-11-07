//! Placeholder for the port of ktlint `ContextReceiverListWrappingRule` (wrapped by detekt as `ContextReceiverListWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ContextReceiverListWrapping",
            rule_set: RULE_SET,
            description: "Wraps the context receiver list containing a context parameter",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ContextReceiverListWrapping { meta: meta.clone() }),
    }
}

struct ContextReceiverListWrapping {
    meta: RuleMeta,
}

impl Rule for ContextReceiverListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
