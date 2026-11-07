//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/DocumentationOverPrivateProperty.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::kdoc::doc_comment;
use super::util::report_at_name;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "Private properties should be named in a self-explanatory manner without the need for a  comment.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DocumentationOverPrivateProperty",
            rule_set: "comments",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(DocumentationOverPrivateProperty { meta: meta.clone() }),
    }
}

struct DocumentationOverPrivateProperty {
    meta: RuleMeta,
}

impl Rule for DocumentationOverPrivateProperty {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &p in ctx.nodes(PROPERTY) {
            // `visitProperty` does not call super: properties nested in properties are not visited.
            if t.ancestor_of_kind(p, PROPERTY).is_some() {
                continue;
            }
            if doc_comment(t, p).is_some() && t.is_private(p) {
                report_at_name(ctx, p, DESCRIPTION.to_owned());
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/DocumentationOverPrivatePropertiesSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn reports_private_property_with_a_comment() {
        let code = trim_indent(
            r#"
            /**
             * asdf
             */
            private val v = 1
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_report_public_property_with_a_comment() {
        let code = trim_indent(
            r#"
            /**
             * asdf
             */
            val v = 1
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_private_property_in_class_with_a_comment() {
        let code = trim_indent(
            r#"
                class Test {
                /**
                 * asdf
                 */
                private val v = 1
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_report_public_property_in_class_with_a_comment() {
        let code = trim_indent(
            r#"
            class Test {
                /**
                 * asdf
                 */
                val v = 1
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
