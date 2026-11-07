//! Placeholder for the port of ktlint `SpacingBetweenFunctionNameAndOpeningParenthesisRule` (wrapped by detekt as `SpacingBetweenFunctionNameAndOpeningParenthesis`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingBetweenFunctionNameAndOpeningParenthesis",
            rule_set: RULE_SET,
            description: "Ensure consistent spacing between function name and opening parenthesis.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingBetweenFunctionNameAndOpeningParenthesis { meta: meta.clone() }),
    }
}

struct SpacingBetweenFunctionNameAndOpeningParenthesis {
    meta: RuleMeta,
}

impl Rule for SpacingBetweenFunctionNameAndOpeningParenthesis {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
