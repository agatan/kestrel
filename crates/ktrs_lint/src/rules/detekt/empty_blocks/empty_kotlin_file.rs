//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyKotlinFile.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::empty_rule;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyKotlinFile", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, _config: &Config| Box::new(EmptyKotlinFile { meta: meta.clone() }),
    }
}

struct EmptyKotlinFile {
    meta: RuleMeta,
}

impl Rule for EmptyKotlinFile {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let text = t.text();
        let package = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE);
        // The file text with the package directive removed is blank.
        let (before, after) = match package {
            Some(p) => (&text[..t.node(p).start as usize], &text[t.node(p).end as usize..]),
            None => (text, ""),
        };
        if !(before.chars().all(char::is_whitespace) && after.chars().all(char::is_whitespace)) {
            return;
        }
        // `Entity.atPackageOrFirstDecl(file)`.
        let Some(element) = package.or_else(|| t.children(NodeId::ROOT).next()) else { return };
        let file_name = ctx.path.rsplit(['/', '\\']).next().unwrap_or(ctx.path);
        ctx.report(element, format!("The empty Kotlin file {file_name} can be removed."));
    }
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyKotlinFileSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, starts, trim_indent};

    #[test]
    fn reports_empty_if_file_is_blank() {
        let findings = lint(super::provider(), "");
        assert_eq!(starts(&findings), [(1, 1)]);
        assert_eq!(messages(&findings), ["The empty Kotlin file Test.kt can be removed."]);
    }

    #[test]
    fn does_report_file_with_package_statement() {
        let code = trim_indent(
            r#"
            package my.packagee
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), [(1, 1)]);
    }

    #[test]
    fn does_not_report_file_with_code() {
        let code = trim_indent(
            r#"
            package my.packagee

            fun myFunction() {}
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
