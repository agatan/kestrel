//! Placeholder for the port of ktlint `BlankLineBeforeDeclarationRule` (wrapped by detekt as `BlankLineBeforeDeclaration`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BlankLineBeforeDeclaration",
            rule_set: RULE_SET,
            description: "A blank line is required before any class or function declaration, and before any list of top level or class properties.",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(BlankLineBeforeDeclaration { meta: meta.clone() }),
    }
}

struct BlankLineBeforeDeclaration {
    meta: RuleMeta,
}

impl Rule for BlankLineBeforeDeclaration {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
