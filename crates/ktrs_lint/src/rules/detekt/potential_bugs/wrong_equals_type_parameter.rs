//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/WrongEqualsTypeParameter.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::report_at_name;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "WrongEqualsTypeParameter",
            rule_set: "potential-bugs",
            description: "Wrong parameter type for `equals()` method found. To correctly override the `equals()` method use `Any?`.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(WrongEqualsTypeParameter { meta: meta.clone() }),
    }
}

struct WrongEqualsTypeParameter {
    meta: RuleMeta,
}

impl Rule for WrongEqualsTypeParameter {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &f in ctx.nodes(FUN) {
            if t.name(f) != Some("equals") || t.is_top_level(f) {
                continue;
            }
            if t.value_parameters(f).len() != 1 || t.has_correct_equals_parameter(f) {
                continue;
            }
            // detekt's visitor descends neither into interfaces nor into named functions.
            let visited = t.ancestors(f).all(|a| !(t.kind(a) == FUN || (t.kind(a) == CLASS && t.is_interface(a))));
            if visited {
                report_at_name(ctx, f, "equals() methods should only take one parameter of type Any?.");
            }
        }
    }
}

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/WrongEqualsTypeParameterSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn findings(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn does_not_report_nullable_any_as_parameter() {
        let code = r#"
            class A {
                override fun equals(other: Any?): Boolean {
                    return super.equals(other)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn reports_a_string_as_parameter() {
        let code = r#"
            class A {
                fun equals(other: String): Boolean {
                    return super.equals(other)
                }
            }
        "#;
        assert_eq!(findings(code), 1);
    }

    #[test]
    fn does_not_report_equals_with_an_additional_parameter() {
        let code = r#"
            class A {
                fun equals(other: Any?, i: Int): Boolean {
                    return super.equals(other)
                }
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_an_overridden_equals_with_a_different_signature() {
        let code = r#"
            interface I {
                fun equals(other: Any?, i: Int): Boolean
                fun equals(): Boolean
            }

            class A : I {
                override fun equals(other: Any?, i: Int): Boolean {
                    return super.equals(other)
                }

                override fun equals() = true
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_an_interface_declaration() {
        let code = r#"
            interface I {
                fun equals(other: String)
            }
        "#;
        assert_eq!(findings(code), 0);
    }

    #[test]
    fn does_not_report_top_level_functions() {
        let code = r#"
            fun equals(other: String) {}
            fun equals(other: Any?) {}
        "#;
        assert_eq!(findings(code), 0);
    }
}
