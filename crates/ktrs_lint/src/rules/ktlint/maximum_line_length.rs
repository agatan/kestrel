//! Placeholder for the port of ktlint `MaxLineLengthRule` (wrapped by detekt as `MaximumLineLength`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MaximumLineLength",
            rule_set: RULE_SET,
            description: "Reports lines with exceeded length",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(MaximumLineLength { meta: meta.clone() }),
    }
}

struct MaximumLineLength {
    meta: RuleMeta,
}

impl Rule for MaximumLineLength {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
