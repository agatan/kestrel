//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/EnumNaming.kt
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
            id: "EnumNaming",
            rule_set: "naming",
            description: "Enum names should follow the naming convention set in detekt's configuration.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(EnumNaming { enum_entry_pattern: regex(meta, config, "enumEntryPattern", "[A-Z][_a-zA-Z0-9]*"), meta: meta.clone() })
        },
    }
}

struct EnumNaming {
    meta: RuleMeta,
    enum_entry_pattern: JavaRegex,
}

impl Rule for EnumNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &entry in ctx.nodes(ENUM_ENTRY) {
            if !t.name(entry).is_some_and(|n| self.enum_entry_pattern.matches(n)) {
                let (start, end) = name_range(t, entry);
                let message = format!("Enum entry names should match the pattern: {}", self.enum_entry_pattern.as_str());
                ctx.report_range(entry, start, end, message);
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/EnumNamingSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, text_locations, trim_indent};

    #[test]
    fn should_use_custom_name_for_enum() {
        let code = trim_indent(
            r#"
            enum class aBbD {
                enum1, enum2
            }
            "#,
        );
        assert!(lint_with(super::provider(), "enumEntryPattern: '^(enum1)|(enum2)$'", &code).is_empty());
    }

    #[test]
    fn should_detect_no_violation() {
        let code = trim_indent(
            r#"
            enum class WorkFlow {
                ACTIVE, NOT_ACTIVE, Unknown, Number1
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn enum_name_that_start_with_lowercase() {
        let code = trim_indent(
            r#"
            enum class WorkFlow {
                default
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn reports_an_underscore_in_enum_name() {
        let code = trim_indent(
            r#"
            enum class WorkFlow {
                _Default
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn no_reports_an_underscore_in_enum_name_because_its_suppressed() {
        let code = trim_indent(
            r#"
            enum class WorkFlow {
                @Suppress("EnumNaming") _Default
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_the_correct_text_location_in_enum_name() {
        let code = trim_indent(
            r#"
            enum class WorkFlow {
                _Default,
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(text_locations(&findings), [(26, 34)]);
        assert_eq!(messages(&findings), ["Enum entry names should match the pattern: [A-Z][_a-zA-Z0-9]*"]);
    }
}
