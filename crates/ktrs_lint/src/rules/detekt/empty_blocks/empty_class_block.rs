//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyClassBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::{is_declaration, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyClassBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyClassBlock { meta: meta.clone() }),
    }
}

struct EmptyClassBlock {
    meta: RuleMeta,
}

impl Rule for EmptyClassBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `visitClassOrObject` also visits enum entries (`KtEnumEntry` is a `KtClass`).
        for kind in [CLASS, OBJECT_DECLARATION, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                if t.is_object_literal(class) || empty_rule::class_has_comment_inside(t, class) {
                    continue;
                }
                let Some(body) = t.class_body(class) else { continue };
                if t.children(body).any(|c| is_declaration(t.kind(c))) {
                    continue;
                }
                // `KtObjectDeclaration.name` of an unnamed companion object is "Companion";
                // other unnamed declarations interpolate as "null".
                let name = match t.name(class) {
                    Some(n) => n,
                    None if t.is_companion(class) => "Companion",
                    None => "null",
                };
                ctx.report(body, format!("The class or object {name} is empty."));
            }
        }
    }
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyClassBlockSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, text_locations, trim_indent};

    #[test]
    fn reports_the_empty_class_body() {
        let findings = lint(super::provider(), "class SomeClass {}");
        assert_eq!(messages(&findings), ["The class or object SomeClass is empty."]);
    }

    #[test]
    fn does_not_report_class_with_comments_in_the_body() {
        let code = trim_indent(
            r#"
            class SomeClass {
                // Some comment to explain what this class is supposed to do
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_class_with_multiline_comments_in_the_body() {
        let code = trim_indent(
            r#"
            class SomeClass {
                /*
                Some comment to explain what this class is supposed to do
                */
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_the_empty_nested_class_body() {
        let code = trim_indent(
            r#"
            class SomeClass {
                class EmptyClass {}
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn reports_the_empty_object_body() {
        let findings = lint(super::provider(), "object SomeObject {}");
        assert_eq!(text_locations(&findings), [(18, 20)]);
    }

    #[test]
    fn does_not_report_the_object_if_it_is_of_an_anonymous_class() {
        let code = trim_indent(
            r#"
            open class Open

            fun f() {
                 object : Open() {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_unnamed_companion_object_and_enum_entry() {
        let code = "class C { companion object {} }\nenum class E { A {} }";
        let findings = lint(super::provider(), code);
        assert_eq!(messages(&findings), ["The class or object Companion is empty.", "The class or object A is empty."]);
    }
}
