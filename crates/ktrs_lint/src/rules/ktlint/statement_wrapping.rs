//! Placeholder for the port of ktlint `StatementWrappingRule` (wrapped by detekt as `StatementWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StatementWrapping",
            rule_set: RULE_SET,
            description: "Block body statements must be placed on a different line than the braces of the body block.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(StatementWrapping { meta: meta.clone() }),
    }
}

struct StatementWrapping {
    meta: RuleMeta,
}

impl Rule for StatementWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
