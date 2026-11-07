//! Placeholder for the port of ktlint `EnumWrappingRule` (wrapped by detekt as `EnumWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EnumWrapping",
            rule_set: RULE_SET,
            description: "An enum should be a single line, or each enum entry has to be placed on a separate line.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(EnumWrapping { meta: meta.clone() }),
    }
}

struct EnumWrapping {
    meta: RuleMeta,
}

impl Rule for EnumWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
