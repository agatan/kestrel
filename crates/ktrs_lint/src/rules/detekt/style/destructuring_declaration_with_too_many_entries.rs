//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/DestructuringDeclarationWithTooManyEntries.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DestructuringDeclarationWithTooManyEntries",
            rule_set: "style",
            description: "Too many entries in a destructuring declaration make the code hard to understand.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(DestructuringDeclarationWithTooManyEntries {
                meta: meta.clone(),
                max_destructuring_entries: config.int_or("maxDestructuringEntries", 3),
            })
        },
    }
}

struct DestructuringDeclarationWithTooManyEntries {
    meta: RuleMeta,
    max_destructuring_entries: i64,
}

impl Rule for DestructuringDeclarationWithTooManyEntries {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &decl in ctx.nodes(DESTRUCTURING_DECLARATION) {
            let entries = t.children_of_kind(decl, DESTRUCTURING_DECLARATION_ENTRY).count();
            if entries as i64 > self.max_destructuring_entries {
                let message =
                    format!("The destructuring declaration contains {entries} but only {} are allowed.", self.max_destructuring_entries);
                ctx.report(decl, message);
            }
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/DestructuringDeclarationWithTooManyEntriesSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, messages, trim_indent};

    #[test]
    fn does_not_report_destructuring_declarations_with_2_or_3_entries() {
        let code = trim_indent(
            r#"
            fun testFun() {
                val (x, y) = Pair(3, 4)
                println(x)
                println(y)

                val (a, b, c) = Triple(1, 2, 3)
                println(a)
                println(b)
                println(c)
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_destructuring_declarations_with_more_than_3_entries() {
        let code = trim_indent(
            r#"
            fun testFun() {
                data class ManyElements(val a: Int, val b: Int, val c: Int, val d: Int)

                val (a, b, c, d) = ManyElements(1, 2, 3, 4)
                println(a)
                println(b)
                println(c)
                println(d)
            }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(messages(&findings), vec!["The destructuring declaration contains 4 but only 3 are allowed."]);
    }

    #[test]
    fn does_not_report_destructuring_declarations_in_lambdas_with_2_or_3_entries() {
        let code = trim_indent(
            r#"
            fun testFun() {
                val items = listOf(Pair(3, 4))

                items.forEach { (a, b) ->
                    println(a)
                    println(b)
                }
            }
            "#,
        );
        assert!(lint(super::provider(), &code).is_empty());
    }

    #[test]
    fn reports_destructuring_declarations_in_lambdas_with_more_than_3_entries() {
        let code = trim_indent(
            r#"
            fun testFun() {
                data class ManyElements(val a: Int, val b: Int, val c: Int, val d: Int)

                val items = listOf(ManyElements(1, 2, 3, 4))
                items.forEach { (a, b, c, d) ->
                    println(a)
                    println(b)
                    println(c)
                    println(d)
                }
            }
            "#,
        );
        assert_eq!(lint(super::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_report_destructuring_declarations_with_2_entries() {
        let code = trim_indent(
            r#"
            fun testFun() {
                val (x, y) = Pair(3, 4)
                println(x)
                println(y)
            }
            "#,
        );
        assert!(lint_with(super::provider(), "maxDestructuringEntries: 2", &code).is_empty());
    }

    #[test]
    fn reports_destructuring_declarations_with_more_than_2_entries() {
        let code = trim_indent(
            r#"
            fun testFun() {
                val (a, b, c) = Triple(1, 2, 3)
                println(a)
                println(b)
                println(c)
            }
            "#,
        );
        assert_eq!(lint_with(super::provider(), "maxDestructuringEntries: 2", &code).len(), 1);
    }
}
