//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/DocumentationOverPrivateFunction.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::kdoc::doc_comment;
use super::util::{name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DocumentationOverPrivateFunction",
            rule_set: "comments",
            description: "Comments for private functions should be avoided. \
                Prefer giving the function an expressive name. \
                Split it up in smaller, self-explaining functions if necessary.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(DocumentationOverPrivateFunction { meta: meta.clone() }),
    }
}

struct DocumentationOverPrivateFunction {
    meta: RuleMeta,
}

impl Rule for DocumentationOverPrivateFunction {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            // `visitNamedFunction` does not call super: functions nested in functions are not visited.
            if t.ancestor_of_kind(f, FUN).is_some() {
                continue;
            }
            if doc_comment(t, f).is_some() && t.is_private(f) {
                let message = format!(
                    "The function {} has a comment. Prefer renaming the function giving it a more self-explanatory name.",
                    name_as_safe_name(t, f)
                );
                report_at_name(ctx, f, message);
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/DocumentationOverPrivateMethodSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    #[test]
    fn reports_private_method_with_a_comment() {
        let code = trim_indent(
            r#"
            class Test {
                /**
                 * asdf
                 */
                private fun f() {}
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(messages(&findings), ["The function f has a comment. Prefer renaming the function giving it a more self-explanatory name."]);
    }

    #[test]
    fn does_not_report_public_method_with_a_comment() {
        let code = trim_indent(
            r#"
            /**
             * asdf
             */
            fun f() {}
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_public_method_in_a_class_with_a_comment() {
        let code = trim_indent(
            r#"
            class Test {
                /**
                 * asdf
                 */
                fun f() {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
