//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnnecessaryBackticks.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

/// `KtTokens.KEYWORDS` (hard keywords) as text.
const KEYWORDS: &[&str] = &[
    "package", "as", "typealias", "class", "interface", "this", "super", "val", "var", "fun", "for", "null", "true", "false", "is", "in",
    "throw", "return", "break", "continue", "object", "if", "else", "while", "do", "try", "when", "!in", "!is", "as?", "typeof",
];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryBackticks",
            rule_set: "style",
            description: "Backticks are unnecessary.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryBackticks { meta: meta.clone() }),
    }
}

struct UnnecessaryBackticks {
    meta: RuleMeta,
}

impl Rule for UnnecessaryBackticks {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &ident in ctx.nodes(IDENTIFIER) {
            // detekt visits the direct children of every KtElement (error elements are not KtElements).
            let Some(parent) = t.parent(ident).filter(|p| t.kind(*p) != ERROR_ELEMENT) else { continue };
            if has_unnecessary_backticks(t, ident) {
                let n = t.node(ident);
                ctx.report_range(parent, n.start, n.end, "Backticks are unnecessary.");
            }
        }
    }
}

fn has_unnecessary_backticks(t: &SyntaxTree, ident: NodeId) -> bool {
    let text = t.node_text(ident);
    if text.len() < 2 || !text.starts_with('`') || !text.ends_with('`') {
        return false;
    }
    let unquoted = &text[1..text.len() - 1];
    if !is_identifier(unquoted) || KEYWORDS.contains(&unquoted) || unquoted.chars().all(|c| c == '_') {
        return false;
    }
    let next = t.strict_parent_of_kinds(ident, &[SHORT_STRING_TEMPLATE_ENTRY]).and_then(|e| t.next_sibling(e));
    can_place_after_simple_name_entry(t, next)
}

/// psiUtil `String.isIdentifier()`: the Kotlin lexer produces exactly one IDENTIFIER token.
fn is_identifier(s: &str) -> bool {
    let tokens = ktrs_syntax::lexer::tokenize(s);
    tokens.len() == 1 && tokens.kinds[0] == IDENTIFIER
}

/// psiUtil `canPlaceAfterSimpleNameEntry`: the following text does not continue the identifier.
fn can_place_after_simple_name_entry(t: &SyntaxTree, element: Option<NodeId>) -> bool {
    let Some(e) = element else { return true };
    t.node_text(e).chars().next().is_none_or(|c| !is_java_identifier_part(c))
}

/// `Character.isJavaIdentifierPart` (approximated with Unicode alphanumerics plus `_` and `$`).
fn is_java_identifier_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnnecessaryBackticksSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    fn check(code: &str) -> Vec<crate::engine::Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    #[test]
    fn class() {
        let code = r#"
            class `Foo` {
                val x: `Foo` = `Foo`()
                val y = ::`Foo`
            }
        "#;
        assert_eq!(check(code).len(), 4);
    }

    #[test]
    fn function() {
        let code = r#"
            fun `foo`() = 1
            val x = `foo`()
            val y = ::`foo`
        "#;
        assert_eq!(check(code).len(), 3);
    }

    #[test]
    fn property() {
        let code = r#"
            val `foo` = ""
            val x = `foo`
            val y = ::`foo`
            val z = `foo`.length
        "#;
        assert_eq!(check(code).len(), 4);
    }

    #[test]
    fn import() {
        assert_eq!(check("import kotlin.`let`").len(), 1);
    }

    #[test]
    fn in_string_template() {
        let code = r#"
            val foo = ""
            val x = "$`foo`"
            val y = "$`foo` bar"
            val z = "${`foo`}bar"
        "#;
        assert_eq!(check(code).len(), 3);
    }

    #[test]
    fn class_with_spaces() {
        let code = r#"
            class `Foo Bar`
            val x: `Foo Bar` = `Foo Bar`()
            val y = ::`Foo Bar`
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn function_with_spaces() {
        let code = r#"
            fun `foo bar`() = 1
            val x = `foo bar`()
            val y = ::`foo bar`
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn property_with_spaces() {
        let code = r#"
            val `foo bar` = ""
            val x = `foo bar`
            val y = ::`foo bar`
            val z = `foo bar`.length
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn keyword() {
        let code = r#"
            val `is` = 1
            val `fun` = 2
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn underscore() {
        let code = r#"
            val `_` = 1
            val `__` = 2
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn import_with_spaces() {
        let code = r#"
            package test
            import test.`Foo Bar`
            class `Foo Bar`
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn in_string_template_not_reported() {
        let code = r#"
            val foo = ""
            val x = "$`foo`bar"
            val `bar baz` = ""
            val y = "$`bar baz`"
        "#;
        assert!(check(code).is_empty());
    }

    #[test]
    fn soft_keywords_are_identifiers() {
        assert!(super::is_identifier("data"));
        assert!(super::is_identifier("value"));
        assert!(!super::is_identifier("fun"));
        assert!(!super::is_identifier("a b"));
    }
}
