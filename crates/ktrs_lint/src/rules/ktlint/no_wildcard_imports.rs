//! Placeholder for the port of ktlint `NoWildcardImportsRule` (wrapped by detekt as `NoWildcardImports`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoWildcardImports",
            rule_set: RULE_SET,
            description: "Detects wildcard imports",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NoWildcardImports { meta: meta.clone() }),
    }
}

struct NoWildcardImports {
    meta: RuleMeta,
}

impl Rule for NoWildcardImports {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
