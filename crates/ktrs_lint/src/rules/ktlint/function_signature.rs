//! Placeholder for the port of ktlint `FunctionSignatureRule` (wrapped by detekt as `FunctionSignature`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "FunctionSignature",
            rule_set: RULE_SET,
            description: "Format signature to be single when possible, multiple lines otherwise.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(FunctionSignature { meta: meta.clone() }),
    }
}

struct FunctionSignature {
    meta: RuleMeta,
}

impl Rule for FunctionSignature {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
