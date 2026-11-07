//! Placeholder for the port of ktlint `NoConsecutiveBlankLinesRule` (wrapped by detekt as `NoConsecutiveBlankLines`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoConsecutiveBlankLines",
            rule_set: RULE_SET,
            description: "Reports consecutive blank lines",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoConsecutiveBlankLines { meta: meta.clone() }),
    }
}

struct NoConsecutiveBlankLines {
    meta: RuleMeta,
}

impl Rule for NoConsecutiveBlankLines {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
