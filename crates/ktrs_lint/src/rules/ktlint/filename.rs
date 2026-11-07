//! Placeholder for the port of ktlint `FilenameRule` (wrapped by detekt as `Filename`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Filename",
            rule_set: RULE_SET,
            description: "Checks if top level class matches the filename",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(Filename { meta: meta.clone() }),
    }
}

struct Filename {
    meta: RuleMeta,
}

impl Rule for Filename {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
