//! Placeholder for the port of ktlint `ClassNamingRule` (wrapped by detekt as `ClassName`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ClassName",
            rule_set: RULE_SET,
            description: "Class or object name should start with an uppercase letter and use camel case.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(ClassName { meta: meta.clone() }),
    }
}

struct ClassName {
    meta: RuleMeta,
}

impl Rule for ClassName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
