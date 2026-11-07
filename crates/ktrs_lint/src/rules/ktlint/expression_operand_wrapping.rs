//! Placeholder for the port of ktlint `ExpressionOperandWrappingRule` (wrapped by detekt as `ExpressionOperandWrapping`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ExpressionOperandWrapping",
            rule_set: RULE_SET,
            description: "Wraps each operand in a multiline expression to a separate line",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ExpressionOperandWrapping { meta: meta.clone() }),
    }
}

struct ExpressionOperandWrapping {
    meta: RuleMeta,
}

impl Rule for ExpressionOperandWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
