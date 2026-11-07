//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ConditionWrappingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! In ktlint 1.8 this rule is deprecated in favour of `ExpressionOperandWrappingRule` and its
//! visitor is empty, so it never reports anything (as under detekt's `ConditionWrapping`).

use super::common::RULE_SET;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ConditionWrapping",
            rule_set: RULE_SET,
            description: "Conditions should be wrapped when expression doesn't fit on one line",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(ConditionWrapping { meta: meta.clone() }),
    }
}

struct ConditionWrapping {
    meta: RuleMeta,
}

impl Rule for ConditionWrapping {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, _ctx: &mut FileContext<'_>) {}
}
