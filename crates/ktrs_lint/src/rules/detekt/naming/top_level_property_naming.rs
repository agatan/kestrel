//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/TopLevelPropertyNaming.kt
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
            id: "TopLevelPropertyNaming",
            rule_set: "naming",
            description: "Top level property names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(TopLevelPropertyNaming {
                constant_pattern: regex(meta, config, "constantPattern", "[A-Z][_A-Z0-9]*"),
                property_pattern: regex(meta, config, "propertyPattern", "[A-Za-z][_A-Za-z0-9]*"),
                private_property_pattern: regex(meta, config, "privatePropertyPattern", "_?[A-Za-z][_A-Za-z0-9]*"),
                meta: meta.clone(),
            })
        },
    }
}

struct TopLevelPropertyNaming {
    meta: RuleMeta,
    constant_pattern: JavaRegex,
    property_pattern: JavaRegex,
    private_property_pattern: JavaRegex,
}

impl Rule for TopLevelPropertyNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            // `isExtensionDeclaration()`: properties with a receiver type are skipped.
            if !t.is_top_level(property) || t.receiver_type_reference(property).is_some() {
                continue;
            }
            let name = t.name(property);
            let (pattern, message) = if t.has_modifier(property, CONST_KEYWORD) {
                (&self.constant_pattern, "Top level constant names should match the pattern")
            } else if t.is_private(property) {
                (&self.private_property_pattern, "Private top level property names should match the pattern")
            } else {
                (&self.property_pattern, "Top level property names should match the pattern")
            };
            if !name.is_some_and(|n| pattern.matches(n)) {
                let (start, end) = name_range(t, property);
                ctx.report_range(property, start, end, format!("{message}: {}", pattern.as_str()));
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/TopLevelPropertyNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    #[test]
    fn should_use_custom_name_top_level_properties() {
        let code = r#"const val lowerCaseConst = """#;
        assert!(lint_with(super::provider(), "constantPattern: '^lowerCaseConst$'", code).is_empty());
    }

    #[test]
    fn constants_on_top_level_should_not_detect_any_constants_not_complying_to_the_naming_rules() {
        let code = trim_indent(
            r#"
            const val MY_NAME_8 = "Artur"
            const val MYNAME = "Artur"
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn constants_on_top_level_should_detect_five_constants_not_complying_to_the_naming_rules() {
        let code = trim_indent(
            r#"
            const val MyNAME = "Artur"
            const val name = "Artur"
            const val nAme = "Artur"
            private const val _nAme = "Artur"
            const val serialVersionUID = 42L
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(findings.len(), 5);
        assert_eq!(messages(&findings)[0], "Top level constant names should match the pattern: [A-Z][_A-Z0-9]*");
    }

    #[test]
    fn should_not_report_on_top_level_extension_properties() {
        let code = r#"val String._foo = "foo""#;
        assert!(lint(super::provider(), code).is_empty());
    }

    #[test]
    fn variables_on_top_level_should_not_report_any() {
        let code = trim_indent(
            r#"
            val name = "Artur"
            val nAme8 = "Artur"
            private val _name = "Artur"
            val serialVersionUID = 42L
            val MY_NAME = "Artur"
            val MYNAME = "Artur"
            val MyNAME = "Artur"
            private val NAME = "Artur"
            val s_d_d_1 = listOf("")
            private val INTERNAL_VERSION = "1.0.0"
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn variables_on_top_level_should_report_non_private_top_level_property_using_underscore() {
        let findings = lint(super::provider(), r#"val _nAme = "Artur""#);
        assert_eq!(messages(&findings), ["Top level property names should match the pattern: [A-Za-z][_A-Za-z0-9]*"]);
    }

    #[test]
    fn variables_on_top_level_should_report_private_top_level_property_using_two_underscores() {
        let findings = lint(super::provider(), r#"private val __NAME = "Artur""#);
        assert_eq!(messages(&findings), ["Private top level property names should match the pattern: _?[A-Za-z][_A-Za-z0-9]*"]);
    }

    #[test]
    fn should_not_care_about_no_top_level_properties() {
        let code = trim_indent(
            r#"
            class Foo{
                val __baz = ""
                companion object {
                  const val __bar = ""
                  val __foo = ""
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
