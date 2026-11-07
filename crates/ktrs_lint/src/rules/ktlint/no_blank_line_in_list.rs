//! Placeholder for the port of ktlint `NoBlankLineInListRule` (wrapped by detekt as `NoBlankLineInList`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoBlankLineInList",
            rule_set: RULE_SET,
            description: "Disallow blank lines in lists before, between or after any list element.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoBlankLineInList { meta: meta.clone() }),
    }
}

struct NoBlankLineInList {
    meta: RuleMeta,
}

impl Rule for NoBlankLineInList {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
