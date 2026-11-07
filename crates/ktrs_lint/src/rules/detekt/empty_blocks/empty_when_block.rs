//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyWhenBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyWhenBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyWhenBlock { meta: meta.clone() }),
    }
}

struct EmptyWhenBlock {
    meta: RuleMeta,
}

impl Rule for EmptyWhenBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &when in ctx.nodes(WHEN) {
            if t.first_child_of_kind(when, WHEN_ENTRY).is_none() {
                ctx.report(when, "This when block is empty.");
            }
        }
    }
}
