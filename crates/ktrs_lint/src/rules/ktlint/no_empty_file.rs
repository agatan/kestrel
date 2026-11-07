//! Placeholder for the port of ktlint `NoEmptyFileRule` (wrapped by detekt as `NoEmptyFile`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoEmptyFile",
            rule_set: RULE_SET,
            description: "Kotlin files must contain at least one declaration",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NoEmptyFile { meta: meta.clone() }),
    }
}

struct NoEmptyFile {
    meta: RuleMeta,
}

impl Rule for NoEmptyFile {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
