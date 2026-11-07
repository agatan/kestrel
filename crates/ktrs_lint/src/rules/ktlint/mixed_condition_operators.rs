//! Placeholder for the port of ktlint `MixedConditionOperatorsRule` (wrapped by detekt as `MixedConditionOperators`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MixedConditionOperators",
            rule_set: RULE_SET,
            description: "Conditions should not use a both '&&' and '||' operators between operators at the same level",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(MixedConditionOperators { meta: meta.clone() }),
    }
}

struct MixedConditionOperators {
    meta: RuleMeta,
}

impl Rule for MixedConditionOperators {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
