//! Placeholder for the port of ktlint `NoBlankLinesInChainedMethodCallsRule` (wrapped by detekt as `NoBlankLinesInChainedMethodCalls`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoBlankLinesInChainedMethodCalls",
            rule_set: RULE_SET,
            description: "Detects blank lines in chained method rules.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoBlankLinesInChainedMethodCalls { meta: meta.clone() }),
    }
}

struct NoBlankLinesInChainedMethodCalls {
    meta: RuleMeta,
}

impl Rule for NoBlankLinesInChainedMethodCalls {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
