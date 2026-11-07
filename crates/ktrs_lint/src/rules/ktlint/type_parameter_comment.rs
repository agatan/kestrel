//! Placeholder for the port of ktlint `TypeParameterCommentRule` (wrapped by detekt as `TypeParameterComment`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TypeParameterComment",
            rule_set: RULE_SET,
            description: "Detect discouraged type parameter comment locations.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(TypeParameterComment { meta: meta.clone() }),
    }
}

struct TypeParameterComment {
    meta: RuleMeta,
}

impl Rule for TypeParameterComment {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
