//! Placeholder for the port of ktlint `ParameterWrappingRule` (wrapped by detekt as `ParameterWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterWrapping",
            rule_set: RULE_SET,
            description: "Type or value of functions and class parameters must wrap if parameters don't fit on a single line",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ParameterWrapping { meta: meta.clone() }),
    }
}

struct ParameterWrapping {
    meta: RuleMeta,
}

impl Rule for ParameterWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
