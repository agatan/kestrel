//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptySecondaryConstructor.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptySecondaryConstructor", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptySecondaryConstructor { meta: meta.clone() }),
    }
}

struct EmptySecondaryConstructor {
    meta: RuleMeta,
}

impl Rule for EmptySecondaryConstructor {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &n in ctx.nodes(SECONDARY_CONSTRUCTOR) {
            // detekt's `visitSecondaryConstructor` does not call `super`, so constructors nested
            // in another secondary constructor (e.g. of a local class) are never visited.
            if t.strict_parent_of_kinds(n, &[SECONDARY_CONSTRUCTOR]).is_some() {
                continue;
            }
            // `KtSecondaryConstructor.bodyExpression`
            empty_rule::report_if_empty_block(ctx, t.body_expression(n), empty_rule::DEFAULT_MESSAGE);
        }
    }
}
