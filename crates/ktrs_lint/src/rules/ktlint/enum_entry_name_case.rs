//! Placeholder for the port of ktlint `EnumEntryNameCaseRule` (wrapped by detekt as `EnumEntryNameCase`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "EnumEntryNameCase",
            rule_set: RULE_SET,
            description: "Reports enum entries with names that don't meet standard conventions.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(EnumEntryNameCase { meta: meta.clone() }),
    }
}

struct EnumEntryNameCase {
    meta: RuleMeta,
}

impl Rule for EnumEntryNameCase {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
