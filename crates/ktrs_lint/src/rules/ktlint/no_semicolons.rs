//! Placeholder for the port of ktlint `NoSemicolonsRule` (wrapped by detekt as `NoSemicolons`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoSemicolons",
            rule_set: RULE_SET,
            description: "Detects semicolons",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoSemicolons { meta: meta.clone() }),
    }
}

struct NoSemicolons {
    meta: RuleMeta,
}

impl Rule for NoSemicolons {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
