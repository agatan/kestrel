//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/NotImplementedDeclaration.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::thrown_expression;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "The NotImplementedDeclaration should only be used when a method stub is necessary. \
This defers the development of the functionality of this function. \
Hence, the `NotImplementedDeclaration` should only serve as a temporary declaration. \
Before releasing, this type of declaration should be removed.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NotImplementedDeclaration",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NotImplementedDeclaration { meta: meta.clone() }),
    }
}

struct NotImplementedDeclaration {
    meta: RuleMeta,
}

impl Rule for NotImplementedDeclaration {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &throw in ctx.nodes(THROW) {
            let callee = thrown_expression(t, throw).and_then(|e| t.callee_expression_if_any(e));
            if callee.is_some_and(|c| t.node_text(c) == "NotImplementedError") {
                ctx.report(throw, DESCRIPTION);
            }
        }
        for &call in ctx.nodes(CALL_EXPRESSION) {
            if t.callee_expression(call).is_some_and(|c| t.node_text(c) == "TODO") && t.value_arguments(call).len() <= 1 {
                ctx.report(call, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/NotImplementedDeclarationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn reports_not_implemented_errors() {
        let code = trim_indent(
            r#"
            fun f() {
                if (1 == 1) throw NotImplementedError()
                throw NotImplementedError()
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 2);
    }

    #[test]
    fn reports_todo_method_calls() {
        let code = trim_indent(
            r#"
            fun f() {
                TODO("not implemented")
                TODO()
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 2);
    }

    #[test]
    fn does_not_report_todo_comments() {
        let code = trim_indent(
            r#"
            fun f() {
                // TODO
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
