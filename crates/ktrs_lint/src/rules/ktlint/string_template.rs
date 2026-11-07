//! Placeholder for the port of ktlint `StringTemplateRule` (wrapped by detekt as `StringTemplate`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StringTemplate",
            rule_set: RULE_SET,
            description: "Detects simplifications in template strings",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(StringTemplate { meta: meta.clone() }),
    }
}

struct StringTemplate {
    meta: RuleMeta,
}

impl Rule for StringTemplate {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
