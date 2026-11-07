//! Placeholder for the port of ktlint `NoEmptyClassBodyRule` (wrapped by detekt as `NoEmptyClassBody`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyClassBody",
            rule_set: RULE_SET,
            description: "Reports empty class bodies",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyClassBody { meta: meta.clone() }),
    }
}

struct NoEmptyClassBody {
    meta: RuleMeta,
}

impl Rule for NoEmptyClassBody {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
