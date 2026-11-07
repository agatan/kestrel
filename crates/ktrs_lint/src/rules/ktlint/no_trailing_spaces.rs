//! Placeholder for the port of ktlint `NoTrailingSpacesRule` (wrapped by detekt as `NoTrailingSpaces`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoTrailingSpaces",
            rule_set: RULE_SET,
            description: "Detects trailing spaces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoTrailingSpaces { meta: meta.clone() }),
    }
}

struct NoTrailingSpaces {
    meta: RuleMeta,
}

impl Rule for NoTrailingSpaces {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
