//! Placeholder for the port of ktlint `NoUnusedImportsRule` (wrapped by detekt as `NoUnusedImports`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoUnusedImports",
            rule_set: RULE_SET,
            description: "Detects unused imports",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoUnusedImports { meta: meta.clone() }),
    }
}

struct NoUnusedImports {
    meta: RuleMeta,
}

impl Rule for NoUnusedImports {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
