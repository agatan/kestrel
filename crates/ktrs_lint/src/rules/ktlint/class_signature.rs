//! Placeholder for the port of ktlint `ClassSignatureRule` (wrapped by detekt as `ClassSignature`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ClassSignature",
            rule_set: RULE_SET,
            description: "Ensure class signatures have a consistent format.",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ClassSignature { meta: meta.clone() }),
    }
}

struct ClassSignature {
    meta: RuleMeta,
}

impl Rule for ClassSignature {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
