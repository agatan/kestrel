//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/OptionalAbstractKeyword.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "OptionalAbstractKeyword",
            rule_set: "style",
            description: "Unnecessary abstract modifier in interface detected. This abstract modifier is unnecessary and thus can be removed.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(OptionalAbstractKeyword { meta: meta.clone() }),
    }
}

struct OptionalAbstractKeyword {
    meta: RuleMeta,
}

impl Rule for OptionalAbstractKeyword {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &class in ctx.nodes(CLASS) {
            if !t.is_interface(class) {
                continue;
            }
            handle_abstract_keyword(ctx, class);
            if let Some(body) = t.class_body(class) {
                for d in t.children(body).filter(|c| matches!(t.kind(*c), PROPERTY | FUN)) {
                    handle_abstract_keyword(ctx, d);
                }
            }
        }
    }
}

fn handle_abstract_keyword(ctx: &mut FileContext<'_>, declaration: NodeId) {
    let t = ctx.tree;
    if let (Some(ml), Some(m)) = (t.modifier_list(declaration), t.modifier(declaration, ABSTRACT_KEYWORD)) {
        let n = t.node(m);
        ctx.report_range(ml, n.start, n.end, "The abstract keyword on this declaration is unnecessary.");
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/OptionalAbstractKeywordSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, text_locations, trim_indent};

    #[test]
    fn does_not_report_abstract_keywords_on_an_interface() {
        assert!(lint(super::provider(), "interface A {}").is_empty());
    }

    #[test]
    fn reports_abstract_interface_with_abstract_property() {
        assert_eq!(lint(super::provider(), "abstract interface A { abstract var x: Int }").len(), 2);
    }

    #[test]
    fn reports_abstract_interface_with_abstract_function() {
        let findings = lint(super::provider(), "abstract interface A { abstract fun x() }");
        assert_eq!(text_locations(&findings), vec![(0, 8), (23, 31)]);
    }

    #[test]
    fn reports_nested_abstract_interface() {
        let code = trim_indent(
            r#"
            class A {
                abstract interface B {
                    abstract fun x()
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 2);
    }

    #[test]
    fn does_not_report_an_abstract_class() {
        assert!(lint(super::provider(), "abstract class A { abstract fun x() }").is_empty());
    }

    #[test]
    fn does_not_report_a_nested_abstract_class_function() {
        let code = trim_indent(
            r#"
            interface I {
                abstract class A {
                    abstract fun dependency()
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }
}
