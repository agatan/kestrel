//! Placeholder for the port of ktlint `FunctionNamingRule` (wrapped by detekt as `FunctionName`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionName",
            rule_set: RULE_SET,
            description: "Function name should start with a lowercase letter (except factory methods) and use camel case.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(FunctionName { meta: meta.clone() }),
    }
}

struct FunctionName {
    meta: RuleMeta,
}

impl Rule for FunctionName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
