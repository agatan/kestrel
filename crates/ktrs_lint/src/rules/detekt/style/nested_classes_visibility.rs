//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/NestedClassesVisibility.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const DESCRIPTION: &str = "The explicit public modifier still results in an internal nested class.";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NestedClassesVisibility",
            rule_set: "style",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NestedClassesVisibility { meta: meta.clone() }),
    }
}

struct NestedClassesVisibility {
    meta: RuleMeta,
}

impl Rule for NestedClassesVisibility {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if t.is_interface(class) || !t.is_top_level(class) || !t.is_internal(class) {
                continue;
            }
            for d in t.body_declarations(class) {
                // KtClassOrObject, excluding enum entries, enum classes and companion objects.
                let nested_class_or_object = matches!(t.kind(d), CLASS | OBJECT_DECLARATION);
                if nested_class_or_object
                    && t.has_modifier(d, PUBLIC_KEYWORD)
                    && !t.has_modifier(d, ENUM_KEYWORD)
                    && !t.has_modifier(d, COMPANION_KEYWORD)
                {
                    ctx.report(d, DESCRIPTION);
                }
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/NestedClassesVisibilitySpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn reports_explicit_public_visibility_in_nested_objects_classes_and_interfaces() {
        let code = r#"
            internal class Outer {
                public interface A
                public object B
                public class C
            }
        "#;
        assert_eq!(count(code), 3);
    }

    #[test]
    fn reports_explicit_public_visibility_in_nested_classes_inside_an_enum() {
        let code = r#"
            internal enum class Outer {
                A;
                public class C
            }
        "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn does_not_report_nested_internal_classes_and_interfaces() {
        let code = r#"
            internal class Outer {
                 class A
                 internal class B
                 enum class E { One }
                 internal interface I
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_private_classes() {
        let code = r#"
            internal class Outer {
                private class A
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_public_enums() {
        let code = r#"
            internal class Outer {
                public enum class E { E1; }
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_companion_object_that_is_explicitly_public() {
        let code = r#"
            internal class Outer {
                public companion object C
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_companion_object() {
        let code = r#"
            internal class Outer {
                companion object C
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_classes_inside_a_private_class() {
        let code = r#"
            private class Outer {
                 class A
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_internal_classes_inside_an_interface() {
        let code = r#"
            internal interface Outer {
                 class A
            }
        "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn does_not_report_nested_classes_with_a_nesting_depth_higher_than_1() {
        let code = r#"
            internal class Outer {
                class C1 {
                    public class C2
                }
            }
        "#;
        assert_eq!(count(code), 0);
    }
}
