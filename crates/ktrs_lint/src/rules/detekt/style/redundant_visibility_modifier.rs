//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/RedundantVisibilityModifier.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Deviation: detekt skips the `public` checks when the compiler's explicit API mode is enabled
//! (`languageVersionSettings`). ktrs has no language settings, so explicit API mode is always
//! `DISABLED`, the default detekt uses when none is configured.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part3::is_local_class_or_object;
use crate::config::Config;
use crate::psi::{is_declaration, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "RedundantVisibilityModifier",
            rule_set: "style",
            description: "Redundant visibility modifiers detected, which can be safely removed.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(RedundantVisibilityModifier { meta: meta.clone() }),
    }
}

struct RedundantVisibilityModifier {
    meta: RuleMeta,
}

impl Rule for RedundantVisibilityModifier {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `ClassVisitor`: every class in the file.
        for &class in ctx.nodes(CLASS) {
            if t.has_modifier(class, PUBLIC_KEYWORD) {
                let name = t.name(class).unwrap_or("null");
                report_at_name(
                    ctx,
                    class,
                    format!("{name} is explicitly marked as public. Public is the default visibility for classes. The public modifier is redundant."),
                );
            }
        }
        // `ChildrenVisitor` runs on the children of each of the file's declarations, so the
        // file's own top-level functions and properties are skipped (a script's are not, since
        // the script itself is the file's declaration).
        for &function in ctx.nodes(FUN) {
            if is_explicitly_public_not_overridden_child(t, function) {
                let name = t.name(function).unwrap_or("null");
                report_at_name(
                    ctx,
                    function,
                    format!("{name} is explicitly marked as public. Functions are public by default so this modifier is redundant."),
                );
            }
        }
        for &property in ctx.nodes(PROPERTY) {
            if is_explicitly_public_not_overridden_child(t, property) {
                let name = t.name(property).unwrap_or("null");
                report_at_name(
                    ctx,
                    property,
                    format!("{name} is explicitly marked as public. Properties are public by default so this modifier is redundant."),
                );
            }
        }
        // `visitDeclaration`: `internal` inside a local or private class.
        for &keyword in ctx.nodes(INTERNAL_KEYWORD) {
            let Some(declaration) = t.parent(keyword).and_then(|ml| t.parent(ml)) else { continue };
            // The declaration's own (first) `internal` modifier: one finding per declaration.
            if !is_declaration(t.kind(declaration)) || t.modifier(declaration, INTERNAL_KEYWORD) != Some(keyword) {
                continue;
            }
            let Some(container) = t.containing_class_or_object(declaration) else { continue };
            if is_local_class_or_object(t, container) || t.is_private(container) {
                let name = declaration_name(t, declaration, container);
                ctx.report(declaration, format!("The `internal` modifier on {name} is redundant and should be removed."));
            }
        }
    }
}

fn is_explicitly_public_not_overridden_child(t: &SyntaxTree, id: NodeId) -> bool {
    !t.is_top_level(id) && t.has_modifier(id, PUBLIC_KEYWORD) && !t.is_override(id)
}

fn report_at_name(ctx: &mut FileContext<'_>, declaration: NodeId, message: String) {
    let ident = ctx.tree.name_or_self(declaration);
    let n = ctx.tree.node(ident);
    let (start, end) = (n.start, n.end);
    ctx.report_range(declaration, start, end, message);
}

/// `KtDeclaration.name`; constructors are named after their class.
fn declaration_name<'a>(t: &'a SyntaxTree, declaration: NodeId, container: NodeId) -> &'a str {
    let named = if matches!(t.kind(declaration), PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR) { container } else { declaration };
    t.name(named).unwrap_or("null")
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/RedundantVisibilityModifierSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn does_not_report_overridden_function_of_abstract_class_with_public_modifier() {
        let code = r#"
            abstract class A {
                abstract protected fun f()
            }

            class Test : A() {
                override public fun f() {}
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_overridden_function_of_abstract_class_without_public_modifier() {
        let code = r#"
            abstract class A {
                abstract protected fun f()
            }

            class Test : A() {
                override fun f() {}
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_overridden_function_of_interface() {
        let code = r#"
            interface A {
                fun f()
            }

            class Test : A {
                override public fun f() {}
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn reports_public_function_in_class() {
        let code = r#"
            class Test {
                public fun f() {}
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn does_not_report_function_in_class_without_modifier() {
        let code = r#"
            class Test {
                fun f() {}
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn reports_public_class() {
        let code = r#"
            public class Test {
                fun f() {}
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_interface_with_public_modifier() {
        let code = r#"
            public interface Test {
                public fun f()
            }
        "#;
        assert_eq!(check(code).len(), 2);
    }

    #[test]
    fn reports_field_with_public_modifier() {
        let code = r#"
            class Test {
                public val str : String = "test"
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn does_not_report_field_without_public_modifier() {
        let code = r#"
            class Test {
                val str : String = "test"
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_overridden_field_without_public_modifier() {
        let code = r#"
            abstract class A {
                abstract val test: String
            }

            class B : A() {
                override val test: String = "valid"
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn does_not_report_overridden_field_with_public_modifier() {
        let code = r#"
            abstract class A {
                abstract val test: String
            }

            class B : A() {
                override public val test: String = "valid"
            }
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn reports_internal_modifier_on_nested_class_in_private_object() {
        let code = r#"
            private object A {
                internal class InternalClass
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    #[test]
    fn reports_internal_modifier_on_function_declaration_in_private_object() {
        let code = r#"
            private object A {
                internal fun internalFunction() {}
            }
        "#;
        assert_eq!(check(code).len(), 1);
    }

    // `does not report public modifiers in strict/warning mode` need explicit API mode, which ktrs
    // does not support (always DISABLED).
    #[test]
    fn reports_public_modifiers_in_disabled_mode() {
        let code = r#"
            public class A {
                public fun f() {}
            }
        "#;
        assert_eq!(check(code).len(), 2);
    }
}
