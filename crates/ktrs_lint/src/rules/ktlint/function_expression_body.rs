//! Placeholder for the port of ktlint `FunctionExpressionBodyRule` (wrapped by detekt as `FunctionExpressionBody`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionExpressionBody",
            rule_set: RULE_SET,
            description: "Function body containing only a return or throw expression should be an expression body.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionExpressionBody { meta: meta.clone() }),
    }
}

struct FunctionExpressionBody {
    meta: RuleMeta,
}

impl Rule for FunctionExpressionBody {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
