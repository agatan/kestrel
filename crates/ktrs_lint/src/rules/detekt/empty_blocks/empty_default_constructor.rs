//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyDefaultConstructor.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyDefaultConstructor", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyDefaultConstructor { meta: meta.clone() }),
    }
}

struct EmptyDefaultConstructor {
    meta: RuleMeta,
}

impl Rule for EmptyDefaultConstructor {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &constructor in ctx.nodes(PRIMARY_CONSTRUCTOR) {
            // detekt's `visitPrimaryConstructor` does not call `super`, so primary constructors
            // nested in another one (classes inside default values) are never visited.
            if t.strict_parent_of_kinds(constructor, &[PRIMARY_CONSTRUCTOR]).is_some() {
                continue;
            }
            let Some(class) = t.parent(constructor) else { continue };
            if has_suitable_signature(t, constructor) && is_not_called(t, class) && !is_expected_or_actual_class(t, class) {
                ctx.report(constructor, "An empty default constructor can be removed.");
            }
        }
    }
}

/// Public (no or `public` visibility modifier), not annotated, without parameters.
fn has_suitable_signature(t: &SyntaxTree, constructor: NodeId) -> bool {
    t.is_public(constructor) && t.annotation_entries(constructor).is_empty() && t.value_parameters(constructor).is_empty()
}

/// No secondary constructor delegates to `this()` without arguments.
fn is_not_called(t: &SyntaxTree, class: NodeId) -> bool {
    !t.secondary_constructors(class).into_iter().any(|sc| {
        t.first_child_of_kind(sc, CONSTRUCTOR_DELEGATION_CALL).is_some_and(|call| {
            // `isCallToThis`: the delegation reference is the `this` keyword (an implicit
            // delegation call has an empty reference).
            let is_call_to_this = t
                .first_child_of_kind(call, CONSTRUCTOR_DELEGATION_REFERENCE)
                .and_then(|r| t.first_child(r))
                .is_some_and(|k| t.kind(k) == THIS_KEYWORD);
            is_call_to_this && t.value_arguments(call).is_empty()
        })
    })
}

/// Classes with the `expect` or `actual` keyword need the explicit default constructor (#1362, #3929).
fn is_expected_or_actual_class(t: &SyntaxTree, class: NodeId) -> bool {
    t.kind(class) == CLASS && (t.has_modifier(class, EXPECT_KEYWORD) || t.has_modifier(class, ACTUAL_KEYWORD))
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyDefaultConstructorSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::lint;

    fn count(code: &str) -> usize {
        lint(super::provider(), code).len()
    }

    #[test]
    fn empty_constructor() {
        assert_eq!(count("class EmptyConstructor()"), 1);
    }

    #[test]
    fn empty_primary_constructor() {
        assert_eq!(count("class EmptyPrimaryConstructor constructor()"), 1);
    }

    #[test]
    fn empty_public_primary_constructor() {
        assert_eq!(count("class EmptyPublicPrimaryConstructor public constructor()"), 1);
    }

    #[test]
    fn primary_constructor_with_parameter() {
        assert_eq!(count("class PrimaryConstructorWithParameter constructor(x: Int)"), 0);
    }

    #[test]
    fn primary_constructor_with_annotation() {
        assert_eq!(count("class PrimaryConstructorWithAnnotation @SafeVarargs constructor()"), 0);
    }

    #[test]
    fn private_primary_constructor() {
        assert_eq!(count("class PrivatePrimaryConstructor private constructor()"), 0);
    }

    #[test]
    fn empty_constructor_is_called() {
        let code = "class EmptyConstructorIsCalled() {\n\n    constructor(i: Int) : this()\n}";
        assert_eq!(count(code), 0);
    }

    #[test]
    fn should_not_report_empty_constructors_for_classes_with_expect_keyword_1362() {
        assert_eq!(count("expect class NeedsConstructor()"), 0);
    }

    #[test]
    fn should_not_report_empty_constructors_for_classes_with_actual_1362() {
        assert_eq!(count("actual class NeedsConstructor actual constructor()"), 0);
    }

    #[test]
    fn should_not_report_empty_constructors_for_annotation_classes_with_expect_keyword_1362() {
        assert_eq!(count("expect annotation class NeedsConstructor()"), 0);
    }

    #[test]
    fn should_not_report_empty_constructors_for_annotation_classes_with_actual_1362() {
        assert_eq!(count("actual annotation class NeedsConstructor actual constructor()"), 0);
    }
}
