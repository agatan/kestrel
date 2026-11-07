//! Placeholder for the port of ktlint `PackageNameRule` (wrapped by detekt as `PackageName`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "PackageName",
            rule_set: RULE_SET,
            description: "Checks package name is formatted correctly",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(PackageName { meta: meta.clone() }),
    }
}

struct PackageName {
    meta: RuleMeta,
}

impl Rule for PackageName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
