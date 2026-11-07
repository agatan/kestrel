//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/UnnecessaryInheritance.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryInheritance",
            rule_set: "style",
            description: "The extended super type is unnecessary.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(UnnecessaryInheritance { meta: meta.clone() }),
    }
}

struct UnnecessaryInheritance {
    meta: RuleMeta,
}

impl Rule for UnnecessaryInheritance {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for kind in [CLASS, OBJECT_DECLARATION] {
            for &c in ctx.nodes(kind) {
                for entry in t.super_type_list_entries(c) {
                    let message = match t.node_text(entry) {
                        "Any()" => "Unnecessary inheritance of 'Any'.",
                        "Object()" => "Unnecessary inheritance of 'Object'.",
                        _ => continue,
                    };
                    let name = t.name_or_self(c);
                    let n = t.node(name);
                    ctx.report_range(c, n.start, n.end, message);
                }
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/UnnecessaryInheritanceSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, trim_indent};

    #[test]
    fn has_unnecessary_super_type_declarations() {
        let code = trim_indent(
            r#"
            class A : Any()
            class B : Object()
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 2);
    }

    #[test]
    fn has_no_unnecessary_super_type_declarations() {
        assert!(lint(super::provider(), "class C : An()").is_empty());
    }
}
