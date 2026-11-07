//! Placeholder for the port of ktlint `ArgumentListWrappingRule` (wrapped by detekt as `ArgumentListWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ArgumentListWrapping",
            rule_set: RULE_SET,
            description: "Reports incorrect argument list wrapping",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ArgumentListWrapping { meta: meta.clone() }),
    }
}

struct ArgumentListWrapping {
    meta: RuleMeta,
}

impl Rule for ArgumentListWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
