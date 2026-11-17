//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/ClassNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ClassNaming",
            rule_set: "naming",
            description: "A class or object name should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ClassNaming { class_pattern: regex(meta, config, "classPattern", "[A-Z][a-zA-Z0-9]*"), meta: meta.clone() })
        },
    }
}

struct ClassNaming {
    meta: RuleMeta,
    class_pattern: JavaRegex,
}

impl Rule for ClassNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [CLASS, OBJECT_DECLARATION] {
            for &class in ctx.nodes(kind) {
                if !super::util::visited_without_super(t, class) {
                    continue;
                }
                // Declarations without a name identifier (object literals, unnamed companions) are skipped.
                let Some(ident) = t.name_identifier(class) else { continue };
                if !self.class_pattern.matches(t.name(class).unwrap_or_default()) {
                    let n = t.node(ident);
                    let message = format!("Class and Object names should match the pattern: {}", self.class_pattern.as_str());
                    ctx.report_range(class, n.start, n.end, message);
                }
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/ClassNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, text_locations, trim_indent};

    #[test]
    fn should_detekt_no_violations_for_abstract_class_implementation() {
        let code = trim_indent(
            r#"
            abstract class AbstractClass {
                abstract fun foo()
            }
            val foo = object : AbstractClass() {
                override fun foo() {}
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_use_custom_name_for_method_and_class() {
        assert!(lint_with(super::provider(), "classPattern: '^aBbD$'", "class aBbD{}").is_empty());
    }

    #[test]
    fn should_detect_no_violations_class_with_numbers() {
        assert!(lint(super::provider(), "class MyClassWithNumbers5").is_empty());
    }

    #[test]
    fn should_detect_no_violations() {
        let code = trim_indent(
            r#"
            class NamingConventions {
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_detect_no_violations_with_class_using_backticks() {
        assert!(lint(super::provider(), "class `NamingConventions`").is_empty());
    }

    #[test]
    fn should_detect_because_it_have_a_underscore() {
        let findings = lint(super::provider(), "class _NamingConventions");
        assert_eq!(text_locations(&findings), [(6, 24)]);
        assert_eq!(messages(&findings), ["Class and Object names should match the pattern: [A-Z][a-zA-Z0-9]*"]);
    }

    #[test]
    fn should_detect_because_it_have_starts_with_lowercase() {
        assert_eq!(text_locations(&lint(super::provider(), "class namingConventions {}")), [(6, 23)]);
    }

    #[test]
    fn should_ignore_the_issue_suppression() {
        let code = trim_indent(
            r#"
            @Suppress("ClassNaming")
            class namingConventions {}
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_detect_any() {
        let code = trim_indent(
            r#"
            data class D(val i: Int, val j: Int)
            fun doStuff() {
                val (_, HOLY_GRAIL) = D(5, 4)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    /// `visitClassOrObject` does not call super (1.23.8 and 2.0): declarations inside a class or
    /// object (nested classes and objects, companions, enum entries, classes in member
    /// functions) are not visited. detekt-cli 1.23.8 reports only `bad_Top` and `local_Class`.
    #[test]
    fn does_not_visit_declarations_inside_classes() {
        let code = "class Outer {\n    class nested_Class\n    object nested_obj\n    companion object low_comp\n    enum class E { A_B }\n    fun m() {\n        class in_member\n    }\n}\n\nobject TestTables {\n    object cities\n}\n\nclass bad_Top\n\nfun f() {\n    class local_Class\n    println(local_Class())\n}\n";
        assert_eq!(crate::rules::detekt::test_util::starts(&lint(super::provider(), code)), [(15, 7), (18, 11)]);
    }
}
