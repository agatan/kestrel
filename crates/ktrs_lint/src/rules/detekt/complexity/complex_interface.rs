//! Port of detekt-rules-complexity/src/main/kotlin/dev/detekt/rules/complexity/ComplexInterface.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use std::collections::HashSet;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::{name_or_null, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ComplexInterface",
            rule_set: "complexity",
            description: "An interface contains too many functions and properties. Large classes tend to handle many things at once. An interface should have one responsibility. Split up large interfaces into smaller ones that are easier to understand.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ComplexInterface {
                meta: meta.clone(),
                allowed_definitions: config.int_or("allowedDefinitions", 10),
                include_static_declarations: config.bool_or("includeStaticDeclarations", false),
                include_private_declarations: config.bool_or("includePrivateDeclarations", false),
                ignore_overloaded: config.bool_or("ignoreOverloaded", false),
            })
        },
    }
}

struct ComplexInterface {
    meta: RuleMeta,
    allowed_definitions: i64,
    include_static_declarations: bool,
    include_private_declarations: bool,
    ignore_overloaded: bool,
}

impl ComplexInterface {
    /// `calculateMembers(body)`: properties plus (distinct, with `ignoreOverloaded`) functions
    /// among the body's declarations, private ones only with `includePrivateDeclarations`.
    fn calculate_members(&self, t: &SyntaxTree, body: NodeId) -> i64 {
        let members = t
            .children(body)
            .filter(|c| matches!(t.kind(*c), PROPERTY | FUN))
            .filter(|c| self.include_private_declarations || !t.is_private(*c));
        let mut property_count = 0;
        let mut function_count = 0;
        // `distinctBy` key: `"<receiver>.<name>"` for extensions, else the (nullable) name.
        let mut seen: HashSet<(Option<&str>, Option<&str>)> = HashSet::new();
        for m in members {
            if t.kind(m) == PROPERTY {
                property_count += 1;
            } else if !self.ignore_overloaded || seen.insert((t.receiver_type_reference(m).map(|r| t.node_text(r)), t.name(m))) {
                function_count += 1;
            }
        }
        property_count + function_count
    }
}

impl Rule for ComplexInterface {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if !t.is_interface(class) {
                continue;
            }
            let Some(body) = t.class_body(class) else {
                continue;
            };
            let mut size = self.calculate_members(t, body);
            if self.include_static_declarations {
                // `companionObject()`: the single companion object, if any.
                let companions = t.companion_objects(class);
                if let [companion] = companions[..] {
                    if let Some(companion_body) = t.class_body(companion) {
                        size += self.calculate_members(t, companion_body);
                    }
                }
            }
            if size > self.allowed_definitions {
                let msg = format!("The interface {} is too complex. Consider splitting it up.", name_or_null(ctx, class));
                report_at_name(ctx, class, msg);
            }
        }
    }
}

// Port of detekt-rules-complexity/src/test/kotlin/dev/detekt/rules/complexity/ComplexInterfaceSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, trim_indent};

    const DEFAULT: &str = "allowedDefinitions: 3";
    const STATIC_DECLARATIONS: &str = "allowedDefinitions: 3\nincludeStaticDeclarations: true";
    const PRIVATE_DECLARATIONS: &str = "allowedDefinitions: 3\nincludePrivateDeclarations: true";
    const IGNORE_OVERLOADED: &str = "allowedDefinitions: 3\nignoreOverloaded: true";

    fn count(config: &str, code: &str) -> usize {
        lint_with(super::provider(), config, &trim_indent(code)).len()
    }

    const INTERFACE_MEMBERS: &str = r#"
        interface I {
            fun f1()
            fun f2()
            val i1: Int
            fun fImpl() {}
        }
    "#;

    #[test]
    fn interface_members_reports_complex_interface() {
        assert_eq!(count(DEFAULT, INTERFACE_MEMBERS), 1);
    }

    #[test]
    fn interface_members_reports_complex_interface_with_include_static_declarations_config() {
        assert_eq!(count(STATIC_DECLARATIONS, INTERFACE_MEMBERS), 1);
    }

    const NESTED_INTERFACE_MEMBERS: &str = r#"
        class I {
            interface Nested {
                fun f1()
                fun f2()
                val i1: Int
                fun fImpl() {}
            }
        }
    "#;

    #[test]
    fn nested_interface_members_reports_complex_interface() {
        assert_eq!(count(DEFAULT, NESTED_INTERFACE_MEMBERS), 1);
    }

    #[test]
    fn nested_interface_members_reports_complex_interface_with_include_static_declarations_config() {
        assert_eq!(count(STATIC_DECLARATIONS, NESTED_INTERFACE_MEMBERS), 1);
    }

    const STATIC_CODE: &str = r#"
        interface I {
            fun f1()
            companion object {
                fun sf() = 0
                const val c = 0
                val v = 0
            }
        }
    "#;

    #[test]
    fn interface_with_static_declarations_does_not_report_static_declarations_per_default() {
        assert_eq!(count(DEFAULT, STATIC_CODE), 0);
    }

    #[test]
    fn interface_with_static_declarations_reports_complex_interface_with_include_static_declarations_config() {
        assert_eq!(count(STATIC_DECLARATIONS, STATIC_CODE), 1);
    }

    const PRIVATE_FUNCTIONS: &str = r#"
        interface I {
            fun f1()
            fun f2()
            val i1: Int
            private fun fImpl() {}
        }
    "#;

    #[test]
    fn private_functions_does_not_report_complex_interface() {
        assert_eq!(count(DEFAULT, PRIVATE_FUNCTIONS), 0);
    }

    #[test]
    fn private_functions_does_report_complex_interface_with_include_private_declarations_config() {
        assert_eq!(count(PRIVATE_DECLARATIONS, PRIVATE_FUNCTIONS), 1);
    }

    const PRIVATE_MEMBERS: &str = r#"
        interface I {
            fun f1()
            fun f2()
            private val i1: Int
                get() = 42
            fun fImpl() {}
        }
    "#;

    #[test]
    fn private_members_does_not_report_complex_interface() {
        assert_eq!(count(DEFAULT, PRIVATE_MEMBERS), 0);
    }

    #[test]
    fn private_members_does_report_complex_interface_with_include_private_declarations_config() {
        assert_eq!(count(PRIVATE_DECLARATIONS, PRIVATE_MEMBERS), 1);
    }

    const OVERLOADED: &str = r#"
        interface I {
            fun f1()
            fun f1(i: Int)
            val i1: Int
            fun fImpl() {}
        }
    "#;

    #[test]
    fn overloaded_methods_reports_complex_interface_with_overloaded_methods() {
        assert_eq!(count(DEFAULT, OVERLOADED), 1);
    }

    #[test]
    fn overloaded_methods_does_not_report_simple_interface_with_ignore_overloaded() {
        assert_eq!(count(IGNORE_OVERLOADED, OVERLOADED), 0);
    }

    #[test]
    fn overloaded_methods_reports_complex_interface_with_extension_methods_with_a_different_receiver() {
        let code = r#"
            interface I {
                fun f1()
                fun String.f1(i: Int)
                val i1: Int
                fun fImpl() {}
            }
        "#;
        assert_eq!(count(IGNORE_OVERLOADED, code), 1);
    }

    #[test]
    fn overloaded_methods_does_not_report_simple_interface_with_extension_methods_with_the_same_receiver() {
        let code = r#"
            interface I {
                fun String.f1()
                fun String.f1(i: Int)
                val i1: Int
                fun fImpl() {}
            }
        "#;
        assert_eq!(count(IGNORE_OVERLOADED, code), 0);
    }

    #[test]
    fn does_not_report_a_simple_interface() {
        let code = r#"
            interface I {
                fun f()
                fun fImpl() {
                    val x = 0 // should not report
                }

                val i: Int
                // a comment shouldn't be detected
            }
        "#;
        assert_eq!(count(DEFAULT, code), 0);
    }

    #[test]
    fn does_not_report_a_simple_interface_with_a_companion_object() {
        let code = r#"
            interface I {
                fun f()

                companion object {
                    fun sf() = 0
                    const val c = 0
                }
            }
        "#;
        assert_eq!(count(DEFAULT, code), 0);
    }

    #[test]
    fn does_not_report_an_empty_interface() {
        assert_eq!(count(DEFAULT, "interface Empty"), 0);
    }

    #[test]
    fn does_not_report_an_interface_that_has_exactly_the_allowed_definitions() {
        let code = r#"
            interface MyInterface{
                fun func1()
                fun func2()
                fun func3()
            }
        "#;
        assert_eq!(count(DEFAULT, code), 0);
    }
}
