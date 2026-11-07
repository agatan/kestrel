//! Placeholder for the port of ktlint `TrailingCommaOnDeclarationSiteRule` (wrapped by detekt as `TrailingCommaOnDeclarationSite`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TrailingCommaOnDeclarationSite",
            rule_set: RULE_SET,
            description: "Rule to mandate/forbid trailing commas at declaration sites",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(TrailingCommaOnDeclarationSite { meta: meta.clone() }),
    }
}

struct TrailingCommaOnDeclarationSite {
    meta: RuleMeta,
}

impl Rule for TrailingCommaOnDeclarationSite {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
