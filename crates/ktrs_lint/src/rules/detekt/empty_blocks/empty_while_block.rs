//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyWhileBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyWhileBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyWhileBlock { meta: meta.clone() }),
    }
}

struct EmptyWhileBlock {
    meta: RuleMeta,
}

impl Rule for EmptyWhileBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &n in ctx.nodes(WHILE) {
            // `KtWhileExpression.body`
            empty_rule::report_if_empty_block(ctx, t.loop_body(n), empty_rule::DEFAULT_MESSAGE);
        }
    }
}
