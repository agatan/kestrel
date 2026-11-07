//! Placeholder for the port of ktlint `FunctionLiteralRule` (wrapped by detekt as `FunctionLiteral`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionLiteral",
            rule_set: RULE_SET,
            description: "Parameters and -> of a function literal should be on the same line as the opening brace.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionLiteral { meta: meta.clone() }),
    }
}

struct FunctionLiteral {
    meta: RuleMeta,
}

impl Rule for FunctionLiteral {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
