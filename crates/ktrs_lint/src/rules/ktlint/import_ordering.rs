//! Placeholder for the port of ktlint `ImportOrderingRule` (wrapped by detekt as `ImportOrdering`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ImportOrdering",
            rule_set: RULE_SET,
            description: "Detects imports in non default order",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ImportOrdering { meta: meta.clone() }),
    }
}

struct ImportOrdering {
    meta: RuleMeta,
}

impl Rule for ImportOrdering {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
