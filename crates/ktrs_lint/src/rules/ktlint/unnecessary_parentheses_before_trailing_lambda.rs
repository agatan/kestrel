//! Placeholder for the port of ktlint `UnnecessaryParenthesesBeforeTrailingLambdaRule` (wrapped by detekt as `UnnecessaryParenthesesBeforeTrailingLambda`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryParenthesesBeforeTrailingLambda",
            rule_set: RULE_SET,
            description: "Ensures there are no unnecessary parentheses before a trailing lambda",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryParenthesesBeforeTrailingLambda { meta: meta.clone() }),
    }
}

struct UnnecessaryParenthesesBeforeTrailingLambda {
    meta: RuleMeta,
}

impl Rule for UnnecessaryParenthesesBeforeTrailingLambda {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
