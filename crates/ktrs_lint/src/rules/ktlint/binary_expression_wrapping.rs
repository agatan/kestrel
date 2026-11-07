//! Placeholder for the port of ktlint `BinaryExpressionWrappingRule` (wrapped by detekt as `BinaryExpressionWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BinaryExpressionWrapping",
            rule_set: RULE_SET,
            description: "Wrap binary expression at the operator reference if the binary expression does not fit on the line",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(BinaryExpressionWrapping { meta: meta.clone() }),
    }
}

struct BinaryExpressionWrapping {
    meta: RuleMeta,
}

impl Rule for BinaryExpressionWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
