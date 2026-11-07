//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/ObjectPropertyNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::name_range;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ObjectPropertyNaming",
            rule_set: "naming",
            description: "Property names inside objects should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(ObjectPropertyNaming {
                constant_pattern: regex(meta, config, "constantPattern", "[A-Za-z][_A-Za-z0-9]*"),
                property_pattern: regex(meta, config, "propertyPattern", "[A-Za-z][_A-Za-z0-9]*"),
                private_property_pattern: regex(meta, config, "privatePropertyPattern", "(_)?[A-Za-z][_A-Za-z0-9]*"),
                meta: meta.clone(),
            })
        },
    }
}

struct ObjectPropertyNaming {
    meta: RuleMeta,
    constant_pattern: JavaRegex,
    property_pattern: JavaRegex,
    private_property_pattern: JavaRegex,
}

impl Rule for ObjectPropertyNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            // `isMember && getNonStrictParentOfType<KtClassOrObject>() is KtObjectDeclaration`
            // (named, companion and literal objects; enum entries are classes).
            let in_object = t.is_member(property)
                && t.strict_parent_of_kinds(property, &[CLASS, OBJECT_DECLARATION, ENUM_ENTRY]).is_some_and(|c| t.kind(c) == OBJECT_DECLARATION);
            if !in_object {
                continue;
            }
            let (pattern, message) = if t.has_modifier(property, CONST_KEYWORD) {
                (&self.constant_pattern, "Object constant names should match the pattern")
            } else if t.is_private(property) {
                (&self.private_property_pattern, "Private object property names should match the pattern")
            } else {
                (&self.property_pattern, "Object property names should match the pattern")
            };
            if !t.name(property).is_some_and(|n| pattern.matches(n)) {
                let (start, end) = name_range(t, property);
                ctx.report_range(property, start, end, format!("{message}: {}", pattern.as_str()));
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/ObjectPropertyNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint, lint_with, messages, starts, trim_indent};

    /// detekt's `NamingSnippet(isPrivate, isConst)`.
    fn negative(is_private: bool, is_const: bool) -> String {
        let p = prefix(is_private, is_const);
        ["MY_NAME_8 = \"Artur\"", "MYNAME = \"Artur\"", "MyNAME = \"Artur\"", "name = \"Artur\"", "nAme = \"Artur\"", "serialVersionUID = 42L"]
            .iter()
            .map(|d| format!("{p}val {d}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn positive(is_private: bool, is_const: bool) -> String {
        format!("{}val _nAme = \"Artur\"", prefix(is_private, is_const))
    }

    fn prefix(is_private: bool, is_const: bool) -> String {
        format!("{}{}", if is_private { "private " } else { "" }, if is_const { "const " } else { "" })
    }

    fn in_object(snippet: &str) -> Vec<Issue> {
        lint(super::provider(), &format!("object O {{\n    {snippet}\n}}"))
    }

    fn in_companion(snippet: &str) -> Vec<Issue> {
        lint(super::provider(), &format!("class C {{\n    companion object {{\n        {snippet}\n    }}\n}}"))
    }

    #[test]
    fn constants_in_object_declarations() {
        assert!(in_object(&negative(false, true)).is_empty());
        let findings = in_object(&positive(false, true));
        assert_eq!(messages(&findings), ["Object constant names should match the pattern: [A-Za-z][_A-Za-z0-9]*"]);
        assert!(in_object(&negative(true, true)).is_empty());
        assert_eq!(in_object(&positive(true, true)).len(), 1);
        assert_eq!(starts(&in_object(&positive(false, true))), [(2, 15)]);
    }

    #[test]
    fn constants_in_companion_object() {
        assert!(in_companion(&negative(false, true)).is_empty());
        assert_eq!(in_companion(&positive(false, true)).len(), 1);
        assert!(in_companion(&negative(true, true)).is_empty());
        assert_eq!(in_companion(&positive(true, true)).len(), 1);
        assert_eq!(starts(&in_companion(&positive(false, true))), [(3, 19)]);
    }

    #[test]
    fn variables_in_objects() {
        assert!(in_object(&negative(false, false)).is_empty());
        let findings = in_object(&positive(false, false));
        assert_eq!(messages(&findings), ["Object property names should match the pattern: [A-Za-z][_A-Za-z0-9]*"]);
        assert!(in_object(&negative(true, false)).is_empty());
        let findings = in_object("private val __NAME = \"Artur\"");
        assert_eq!(messages(&findings), ["Private object property names should match the pattern: (_)?[A-Za-z][_A-Za-z0-9]*"]);
    }

    const CUSTOM_CONFIG: &str = "constantPattern: '_[A-Za-z]*'\nprivatePropertyPattern: '.*'";

    #[test]
    fn custom_config_should_not_detect_constants_in_object_with_underscores() {
        let code = trim_indent(
            r#"
            object O {
                const val _NAME = "Artur"
                const val _name = "Artur"
            }
            "#,
        );
        assert!(lint_with(super::provider(), CUSTOM_CONFIG, &code).is_empty());
    }

    #[test]
    fn custom_config_should_not_detect_private_properties_in_object() {
        let code = trim_indent(
            r#"
            object O {
                private val __NAME = "Artur"
                private val _1234 = "Artur"
            }
            "#,
        );
        assert!(lint_with(super::provider(), CUSTOM_CONFIG, &code).is_empty());
    }

    #[test]
    fn local_properties_should_not_detect_local_properties() {
        let code = trim_indent(
            r#"
            object O {
                fun foo() {
                    val somethingElse = 1
                }
            }
            "#,
        );
        assert!(lint_with(super::provider(), "propertyPattern: 'valid'", &code).is_empty());
    }

    #[test]
    fn top_level_properties_should_not_detect_top_level_properties() {
        assert!(lint(super::provider(), "val _invalidNaming = 1").is_empty());
    }

    #[test]
    fn should_not_detect_class_properties() {
        let code = trim_indent(
            r#"
            class O {
                val _invalidNaming = 1
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn should_not_detect_properties_of_class_in_object_declaration() {
        let code = trim_indent(
            r#"
            object A {
                class O {
                    val _invalidNaming = 1
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
