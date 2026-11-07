//! Placeholder for the port of ktlint `AnnotationSpacingRule` (wrapped by detekt as `AnnotationSpacing`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AnnotationSpacing",
            rule_set: RULE_SET,
            description: "There should not be empty lines between an annotation and the object that it's annotating",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(AnnotationSpacing { meta: meta.clone() }),
    }
}

struct AnnotationSpacing {
    meta: RuleMeta,
}

impl Rule for AnnotationSpacing {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
