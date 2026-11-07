//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyFinallyBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyFinallyBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyFinallyBlock { meta: meta.clone() }),
    }
}

struct EmptyFinallyBlock {
    meta: RuleMeta,
}

impl Rule for EmptyFinallyBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &n in ctx.nodes(FINALLY) {
            // `KtFinallySection.finalExpression`
            empty_rule::report_if_empty_block(ctx, t.first_child_of_kind(n, BLOCK), empty_rule::DEFAULT_MESSAGE);
        }
    }
}
