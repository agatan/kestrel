//! Placeholder for the port of ktlint `MultilineExpressionWrappingRule` (wrapped by detekt as `MultilineExpressionWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultilineExpressionWrapping",
            rule_set: RULE_SET,
            description: "Multiline expression on the right hand side of an expression must start on a separate line.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(MultilineExpressionWrapping { meta: meta.clone() }),
    }
}

struct MultilineExpressionWrapping {
    meta: RuleMeta,
}

impl Rule for MultilineExpressionWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
