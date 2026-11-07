//! Placeholder for the port of ktlint `IfElseWrappingRule` (wrapped by detekt as `IfElseWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "IfElseWrapping",
            rule_set: RULE_SET,
            description: "A single line if-statement may contain no more than one else-branch.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(IfElseWrapping { meta: meta.clone() }),
    }
}

struct IfElseWrapping {
    meta: RuleMeta,
}

impl Rule for IfElseWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
