//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyCatchBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

const DESCRIPTION: &str = "Empty catch block detected. Empty catch blocks indicate that an exception is ignored and not handled.";
const MESSAGE: &str = "Empty catch block detected. If the exception can be safely ignored, name the exception according to one of the exemptions as per the configuration of this rule.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyCatchBlock", DESCRIPTION),
        create: |meta, config: &Config| {
            Box::new(EmptyCatchBlock {
                meta: meta.clone(),
                allowed_exception_name_regex: regex(meta, config, "allowedExceptionNameRegex", "_|(ignore|expected).*"),
            })
        },
    }
}

struct EmptyCatchBlock {
    meta: RuleMeta,
    allowed_exception_name_regex: JavaRegex,
}

impl Rule for EmptyCatchBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &catch in ctx.nodes(CATCH) {
            // detekt-psi-utils `KtCatchClause.isAllowedExceptionName`: the catch parameter's name
            // fully matches the regex.
            let allowed = t
                .value_parameters(catch)
                .first()
                .and_then(|p| t.name(*p))
                .is_some_and(|n| self.allowed_exception_name_regex.matches(n));
            if allowed {
                continue;
            }
            // `catchBody`: the first expression child.
            empty_rule::report_if_empty_block(ctx, t.first_expression_child(catch), MESSAGE);
        }
    }
}
