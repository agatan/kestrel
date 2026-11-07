//! Placeholder for the port of ktlint `StringTemplateIndentRule` (wrapped by detekt as `StringTemplateIndent`); not yet ported.

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "StringTemplateIndent",
            rule_set: RULE_SET,
            description: "Enforce consistent multiline string template indentation which are post-fixed with .trimIndent()",
            active_by_default: false,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(StringTemplateIndent { meta: meta.clone() }),
    }
}

struct StringTemplateIndent {
    meta: RuleMeta,
}

impl Rule for StringTemplateIndent {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
