//! Placeholder for the port of ktlint `NoEmptyFirstLineInClassBodyRule` (wrapped by detekt as `NoEmptyFirstLineInClassBody`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyFirstLineInClassBody",
            rule_set: RULE_SET,
            description: "Disallow blank lines at start of a class body.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyFirstLineInClassBody { meta: meta.clone() }),
    }
}

struct NoEmptyFirstLineInClassBody {
    meta: RuleMeta,
}

impl Rule for NoEmptyFirstLineInClassBody {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
