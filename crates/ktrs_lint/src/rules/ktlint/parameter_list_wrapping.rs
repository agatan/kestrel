//! Placeholder for the port of ktlint `ParameterListWrappingRule` (wrapped by detekt as `ParameterListWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ParameterListWrapping",
            rule_set: RULE_SET,
            description: "Detects mis-aligned parameter lists",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ParameterListWrapping { meta: meta.clone() }),
    }
}

struct ParameterListWrapping {
    meta: RuleMeta,
}

impl Rule for ParameterListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
