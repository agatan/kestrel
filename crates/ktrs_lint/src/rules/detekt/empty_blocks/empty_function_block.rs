//! Port of detekt-rules-empty-blocks/src/main/kotlin/dev/detekt/rules/emptyblocks/EmptyFunctionBlock.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::empty_rule;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: empty_rule::meta("EmptyFunctionBlock", empty_rule::DEFAULT_DESCRIPTION),
        create: |meta, config: &Config| {
            Box::new(EmptyFunctionBlock { meta: meta.clone(), ignore_overridden: config.bool_or("ignoreOverridden", false) })
        },
    }
}

struct EmptyFunctionBlock {
    meta: RuleMeta,
    ignore_overridden: bool,
}

impl Rule for EmptyFunctionBlock {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &function in ctx.nodes(FUN) {
            if t.is_open(function) {
                continue;
            }
            let body = t.body_expression(function);
            // `isDefaultFunction`: the nearest enclosing `KtClass` (classes, interfaces and enum
            // entries) is an interface and the function has a body.
            let in_interface = t.strict_parent_of_kinds(function, &[CLASS, ENUM_ENTRY]).is_some_and(|c| t.is_interface(c));
            if in_interface && body.is_some() {
                continue;
            }
            // Overridden functions are reported only if their body has no comment either; that
            // is the same verdict as for other functions (see `empty_rule::is_empty_block`).
            if self.ignore_overridden && t.is_override(function) {
                continue;
            }
            empty_rule::report_if_empty_block(ctx, body, empty_rule::DEFAULT_MESSAGE);
        }
    }
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyFunctionBlockSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, starts, trim_indent};

    #[test]
    fn should_flag_function_with_protected_modifier() {
        let code = trim_indent(
            r#"
            class A {
                protected fun stuff() {}
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), [(2, 27)]);
    }

    #[test]
    fn should_not_flag_function_with_open_modifier() {
        let code = trim_indent(
            r#"
            open class A {
                open fun stuff() {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_flag_a_default_function_in_an_interface() {
        let code = trim_indent(
            r#"
            interface I {
                fun stuff() {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_flag_the_nested_empty_function() {
        let code = trim_indent(
            r#"
            fun a() {
                fun b() {}
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), [(2, 13)]);
    }

    const OVERRIDDEN: &str = r#"
        fun empty() {}

        open class Base {
            open fun stuff() {}
        }

        class A : Base() {
            override fun stuff() {}
        }

        class B : Base() {
            override fun stuff() {
                TODO("Implement this")
            }
        }

        class C : Base() {
            override fun stuff() {
                // this is necessary...
            }
        }
    "#;

    #[test]
    fn some_overridden_functions_should_flag_empty_block_in_overridden_function() {
        assert_eq!(lint(super::provider(), &trim_indent(OVERRIDDEN)).len(), 2);
    }

    #[test]
    fn some_overridden_functions_should_not_flag_overridden_functions() {
        let findings = lint_with(super::provider(), "ignoreOverridden: true", &trim_indent(OVERRIDDEN));
        assert_eq!(starts(&findings), [(1, 13)]);
    }

    const INTERFACES: &str = r#"
        private interface Listener {
            fun listenThis()

            fun listenThat()
        }

        private class AnimationEndListener : Listener {
            override fun listenThis() {
                // no-op
            }

            override fun listenThat() {

            }
        }
    "#;

    #[test]
    fn some_overridden_functions_when_implementing_interfaces_should_not_flag_overridden_functions_with_commented_body() {
        assert_eq!(starts(&lint(super::provider(), &trim_indent(INTERFACES))), [(12, 31)]);
    }

    #[test]
    fn some_overridden_functions_when_implementing_interfaces_should_not_flag_overridden_functions_with_ignore_overridden() {
        assert!(lint_with(super::provider(), "ignoreOverridden: true", &trim_indent(INTERFACES)).is_empty());
    }
}
