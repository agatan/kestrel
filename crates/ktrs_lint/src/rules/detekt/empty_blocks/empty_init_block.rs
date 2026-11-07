//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyInitBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyInitBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyInitBlock { meta: meta.clone() }),
    }
}

struct EmptyInitBlock {
    meta: RuleMeta,
}

impl Rule for EmptyInitBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &n in ctx.nodes(CLASS_INITIALIZER) {
            // detekt's `visitClassInitializer` does not call `super`, so initializers nested in
            // another initializer (e.g. of a local class) are never visited.
            if t.strict_parent_of_kinds(n, &[CLASS_INITIALIZER]).is_some() {
                continue;
            }
            // `KtClassInitializer.body`
            empty_rule::report_if_empty_block(ctx, t.body_expression(n), empty_rule::DEFAULT_MESSAGE);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::lint;

    #[test]
    fn does_not_visit_initializers_nested_in_an_initializer() {
        let code = "class A {\n    init {\n        class B { init {} }\n    }\n}";
        assert!(lint(super::provider(), code).is_empty());
    }
}
