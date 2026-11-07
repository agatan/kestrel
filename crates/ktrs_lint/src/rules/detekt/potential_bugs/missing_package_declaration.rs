//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/MissingPackageDeclaration.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MissingPackageDeclaration",
            rule_set: "potential-bugs",
            description: "Kotlin source files should define a package.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(MissingPackageDeclaration { meta: meta.clone() }),
    }
}

struct MissingPackageDeclaration {
    meta: RuleMeta,
}

impl Rule for MissingPackageDeclaration {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `packageDirective?.text.isNullOrBlank()`
        let missing = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE).is_none_or(|pd| t.node_text(pd).trim().is_empty());
        if missing {
            ctx.report(NodeId::ROOT, "The file does not contain a package declaration.");
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/MissingPackageDeclarationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn should_pass_if_package_declaration_is_declared() {
        let code = trim_indent(
            r#"
            package foo.bar

            class C
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_report_if_package_declaration_is_missing() {
        assert_eq!(lint(super::provider(), "class C").len(), 1);
    }
}
