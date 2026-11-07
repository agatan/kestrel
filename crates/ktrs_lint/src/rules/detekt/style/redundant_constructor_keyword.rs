//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/RedundantConstructorKeyword.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "RedundantConstructorKeyword",
            rule_set: "style",
            description: "Redundant `constructor` modifier can be removed.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(RedundantConstructorKeyword { meta: meta.clone() }),
    }
}

struct RedundantConstructorKeyword {
    meta: RuleMeta,
}

impl Rule for RedundantConstructorKeyword {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &constructor in ctx.nodes(PRIMARY_CONSTRUCTOR) {
            let Some(class) = t.containing_class_or_object(constructor).filter(|c| t.kind(*c) == CLASS) else { continue };
            if t.first_child_of_kind(constructor, CONSTRUCTOR_KEYWORD).is_some()
                && t.modifier_list(constructor).is_none()
                && !has_previous_comment(t, constructor)
            {
                // `KtPrimaryConstructor.name` is the containing class' name.
                let name = t.name(class).unwrap_or("null");
                ctx.report(constructor, format!("The `constructor` keyword on {name} is redundant and should be removed."));
            }
        }
    }
}

/// A comment among the whitespace/comment siblings directly preceding `id`.
fn has_previous_comment(t: &SyntaxTree, id: NodeId) -> bool {
    let mut cur = t.prev_sibling(id);
    while let Some(c) = cur.filter(|c| t.kind(*c).is_trivia()) {
        if t.kind(c) != WHITE_SPACE {
            return true;
        }
        cur = t.prev_sibling(c);
    }
    false
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/RedundantConstructorKeywordSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn report_on_data_class_with_redundant_constructor_keyword() {
        let findings = check("data class Foo constructor(val foo: Int)");
        assert_eq!(messages(&findings), ["The `constructor` keyword on Foo is redundant and should be removed."]);
    }

    #[test]
    fn report_on_abstract_class_with_redundant_constructor_keyword() {
        let findings = check("abstract class Foo constructor(val foo: Int)");
        assert_eq!(messages(&findings), ["The `constructor` keyword on Foo is redundant and should be removed."]);
    }

    #[test]
    fn report_on_class_with_annotated_parameter() {
        let findings = check(
            r#"
            annotation class Ann

            class AnnotatedParam constructor(@Ann x: Double) {
                val y = x
            }
            "#,
        );
        assert_eq!(messages(&findings), ["The `constructor` keyword on AnnotatedParam is redundant and should be removed."]);
    }

    #[test]
    fn report_on_annotation_class() {
        let findings = check("annotation class Foo constructor(val foo: Int)");
        assert_eq!(messages(&findings), ["The `constructor` keyword on Foo is redundant and should be removed."]);
    }

    #[test]
    fn does_not_report_class_without_constructor_keyword() {
        assert!(check("data class Foo(val foo: Int)").is_empty());
    }

    #[test]
    fn does_not_report_on_constructor_with_comments() {
        let code = r#"
            class WithComments
            // my comment
            constructor(val foo: Int)
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_on_private_constructor() {
        assert!(check("class Foo private constructor(val foo: Int)").is_empty());
    }

    #[test]
    fn does_not_report_if_annotated_constructor() {
        let code = "annotation class Ann           \n\nclass Foo @Ann constructor(val foo: Int)";
        assert!(lint(super::provider(), code).is_empty());
    }
}
